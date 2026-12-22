use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use pertisk_common::rpc::drop_reason_name;
use pertisk_common::rpc::DropInfo;
#[cfg(target_os = "linux")]
use pertisk_common::DropEvent;
use pertisk_common::{DROP_EVENT_KEEP, DROP_EVENT_RATE};
use tokio::sync::Mutex;
#[cfg(target_os = "linux")]
use tracing::warn;

use crate::server::SharedState;

pub struct Hub {
    pub ready: AtomicBool,
    pub attach_failures: AtomicU64,
    pub policy_compile_failures: Arc<AtomicU64>,
    pub drops: Mutex<VecDeque<DropInfo>>,
    pub state: Mutex<Option<SharedState>>,
    pub flows: std::sync::OnceLock<Arc<crate::flows::FlowHub>>,
}

impl Hub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            ready: AtomicBool::new(false),
            attach_failures: AtomicU64::new(0),
            policy_compile_failures: Arc::new(AtomicU64::new(0)),
            drops: Mutex::new(VecDeque::new()),
            state: Mutex::new(None),
            flows: std::sync::OnceLock::new(),
        })
    }

    pub fn set_ready(&self, ready: bool) {
        self.ready.store(ready, Ordering::Relaxed);
    }

    pub fn inc_attach_failure(&self) {
        self.attach_failures.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn spawn_drop_reader(hub: Arc<Hub>, mut ring: RingSource) {
    tokio::spawn(async move {
        let mut window = Instant::now();
        let mut accepted = 0u32;
        loop {
            while let Some(event) = ring.next_event() {
                if window.elapsed() >= Duration::from_secs(1) {
                    window = Instant::now();
                    accepted = 0;
                }
                if accepted >= DROP_EVENT_RATE {
                    continue;
                }
                accepted += 1;
                let mut drops = hub.drops.lock().await;
                if drops.len() >= DROP_EVENT_KEEP {
                    drops.pop_front();
                }
                drops.push_back(event);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
}

pub enum RingSource {
    #[cfg(target_os = "linux")]
    Live(aya::maps::RingBuf<aya::maps::MapData>),
    Empty,
}

impl RingSource {
    fn next_event(&mut self) -> Option<DropInfo> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Live(ring) => {
                let item = ring.next()?;
                let bytes: &[u8] = &item;
                if bytes.len() < std::mem::size_of::<DropEvent>() {
                    warn!("short drop event");
                    return None;
                }
                let mut event = DropEvent {
                    src: 0,
                    dst: 0,
                    sport: 0,
                    dport: 0,
                    proto: 0,
                    reason: 0,
                    pad: 0,
                };
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        bytes.as_ptr(),
                        (&mut event as *mut DropEvent).cast::<u8>(),
                        std::mem::size_of::<DropEvent>(),
                    );
                }
                Some(DropInfo {
                    src: std::net::Ipv4Addr::from(event.src),
                    dst: std::net::Ipv4Addr::from(event.dst),
                    sport: event.sport,
                    dport: event.dport,
                    proto: event.proto,
                    reason: drop_reason_name(u32::from(event.reason)).to_string(),
                })
            }
            Self::Empty => None,
        }
    }
}
