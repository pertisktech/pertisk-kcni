use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// Service frontend as stored in conntrack: address, port, protocol.
pub(crate) type Frontend<A> = (A, u16, u8);

/// Backends currently programmed for each Service frontend. Service conntrack
/// entries that point at a backend missing from this set are stale: the
/// datapath would keep translating the connection to an address that no
/// longer serves it, so the client hangs instead of getting a reset.
pub(crate) struct LiveBackends<A> {
    frontends: HashMap<Frontend<A>, HashSet<(A, u16)>>,
}

impl<A: Copy + Eq + Hash> LiveBackends<A> {
    pub(crate) fn new() -> Self {
        Self {
            frontends: HashMap::new(),
        }
    }

    pub(crate) fn insert(
        &mut self,
        frontend: Frontend<A>,
        backends: impl IntoIterator<Item = (A, u16)>,
    ) {
        self.frontends.entry(frontend).or_default().extend(backends);
    }

    pub(crate) fn contains(&self, frontend: Frontend<A>, backend: (A, u16)) -> bool {
        self.frontends
            .get(&frontend)
            .is_some_and(|set| set.contains(&backend))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TCP: u8 = 6;
    const UDP: u8 = 17;

    #[test]
    fn keeps_programmed_backend() {
        let mut live = LiveBackends::new();
        live.insert((1u32, 80, TCP), [(10, 8080), (11, 8080)]);
        assert!(live.contains((1, 80, TCP), (10, 8080)));
        assert!(live.contains((1, 80, TCP), (11, 8080)));
    }

    #[test]
    fn removed_backend_is_stale() {
        let mut live = LiveBackends::new();
        live.insert((1u32, 80, TCP), [(11, 8080)]);
        assert!(!live.contains((1, 80, TCP), (10, 8080)));
    }

    #[test]
    fn backend_port_and_protocol_must_match() {
        let mut live = LiveBackends::new();
        live.insert((1u32, 80, TCP), [(10, 8080)]);
        assert!(!live.contains((1, 80, TCP), (10, 9090)));
        assert!(!live.contains((1, 80, UDP), (10, 8080)));
    }

    #[test]
    fn removed_frontend_is_stale() {
        let mut live = LiveBackends::new();
        live.insert((1u32, 80, TCP), [(10, 8080)]);
        assert!(!live.contains((2, 30080, TCP), (10, 8080)));
    }

    #[test]
    fn repeated_frontend_merges_backends() {
        let mut live = LiveBackends::new();
        live.insert(([0u8; 16], 80, TCP), [([1u8; 16], 8080)]);
        live.insert(([0u8; 16], 80, TCP), [([2u8; 16], 8080)]);
        assert!(live.contains(([0; 16], 80, TCP), ([1; 16], 8080)));
        assert!(live.contains(([0; 16], 80, TCP), ([2; 16], 8080)));
    }
}
