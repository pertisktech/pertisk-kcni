//! UI/API authentication. `password` mode checks a username and password loaded
//! from the chart Secret, then issues an HttpOnly session cookie. Authenticated
//! callers see every namespace.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use sha2::{Digest, Sha256};

pub const COOKIE: &str = "pertisk_session";
const SESSION_TTL: Duration = Duration::from_secs(8 * 3600);

#[derive(Clone, Debug, Default)]
pub struct Access {
    pub all: bool,
    pub namespaces: HashSet<String>,
    pub user: Option<String>,
}

impl Access {
    pub fn all() -> Self {
        Self {
            all: true,
            ..Default::default()
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn namespaces(list: impl IntoIterator<Item = String>) -> Self {
        Self {
            all: false,
            namespaces: list.into_iter().collect(),
            user: None,
        }
    }

    pub fn sees(&self, ns: Option<&str>) -> bool {
        self.all || ns.is_some_and(|ns| self.namespaces.contains(ns))
    }

    /// Cluster-scoped endpoints (world, nodes) are visible when the other side is.
    pub fn sees_any<'a>(&self, mut namespaces: impl Iterator<Item = Option<&'a str>>) -> bool {
        self.all || namespaces.any(|ns| self.sees(ns))
    }
}

struct Session {
    created: Instant,
    access: Arc<Access>,
}

pub struct Auth {
    pub enabled: bool,
    pub secure_cookie: bool,
    username: String,
    password: String,
    sessions: Mutex<HashMap<String, Session>>,
}

impl Auth {
    pub fn new(enabled: bool, secure_cookie: bool, username: String, password: String) -> Self {
        Self {
            enabled,
            secure_cookie,
            username,
            password,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Validate credentials and open a session. Returns the session id.
    pub async fn login(&self, username: &str, password: &str) -> Result<(String, Arc<Access>)> {
        if !self.enabled {
            let access = Arc::new(Access {
                user: Some("anonymous".into()),
                ..Access::all()
            });
            return Ok((String::new(), access));
        }
        if !secret_eq(username, &self.username) || !secret_eq(password, &self.password) {
            bail!("invalid username or password");
        }
        let access = Arc::new(Access {
            user: Some(self.username.clone()),
            ..Access::all()
        });
        let id = random_id()?;
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, s| s.created.elapsed() < SESSION_TTL);
        sessions.insert(
            id.clone(),
            Session {
                created: Instant::now(),
                access: Arc::clone(&access),
            },
        );
        Ok((id, access))
    }

    pub fn logout(&self, session: &str) {
        self.sessions.lock().unwrap().remove(session);
    }

    /// Resolve the caller from a session cookie.
    pub async fn resolve(
        &self,
        session: Option<&str>,
        _bearer: Option<&str>,
    ) -> Option<Arc<Access>> {
        if !self.enabled {
            return Some(Arc::new(Access::all()));
        }
        let id = session?;
        let mut sessions = self.sessions.lock().unwrap();
        let expired = sessions
            .get(id)
            .is_some_and(|s| s.created.elapsed() >= SESSION_TTL);
        if expired {
            sessions.remove(id);
            return None;
        }
        sessions.get(id).map(|s| Arc::clone(&s.access))
    }
}

/// Compare secrets without leaking length through early return of the raw
/// strings: both sides are hashed first.
fn secret_eq(left: &str, right: &str) -> bool {
    let a = Sha256::digest(left.as_bytes());
    let b = Sha256::digest(right.as_bytes());
    a.iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

fn random_id() -> Result<String> {
    let mut buf = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn cookie_value<'a>(header: Option<&'a str>, name: &str) -> Option<&'a str> {
    header?
        .split(';')
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_scoping() {
        let a = Access::namespaces(["shop".to_string()]);
        assert!(a.sees(Some("shop")));
        assert!(!a.sees(Some("other")));
        assert!(!a.sees(None));
        assert!(a.sees_any([None, Some("shop")].into_iter()));
        assert!(Access::all().sees(None));
    }

    #[test]
    fn parses_cookie_and_random_ids() {
        assert_eq!(
            cookie_value(Some("a=1; pertisk_session=abc; b=2"), COOKIE),
            Some("abc")
        );
        assert_eq!(cookie_value(None, COOKIE), None);
        let id = random_id().unwrap();
        assert_eq!(id.len(), 64);
        assert_ne!(id, random_id().unwrap());
    }

    #[tokio::test]
    async fn disabled_auth_sees_everything() {
        let auth = Auth::new(false, false, String::new(), String::new());
        assert!(auth.resolve(None, None).await.unwrap().all);
        let enabled = Auth::new(true, false, "admin".into(), "secret".into());
        assert!(enabled.resolve(None, None).await.is_none());
        assert!(enabled.resolve(Some("missing"), None).await.is_none());
    }

    #[tokio::test]
    async fn password_login_opens_a_session() {
        let auth = Auth::new(true, false, "admin".into(), "secret".into());
        assert!(auth.login("admin", "wrong").await.is_err());
        assert!(auth.login("other", "secret").await.is_err());
        let (id, access) = auth.login("admin", "secret").await.unwrap();
        assert_eq!(access.user.as_deref(), Some("admin"));
        assert!(access.all);
        assert!(auth.resolve(Some(&id), None).await.unwrap().all);
        auth.logout(&id);
        assert!(auth.resolve(Some(&id), None).await.is_none());
    }
}
