//! UI/API authentication. `token` mode accepts a Kubernetes bearer token
//! (header or login form), validates it with TokenReview, and scopes visible
//! namespaces with SubjectAccessReview `list pods`.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tokio::task::JoinSet;

use crate::inventory::SharedInventory;
use crate::kube::Kube;

pub const COOKIE: &str = "pertisk_session";
const ACCESS_TTL: Duration = Duration::from_secs(60);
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

#[derive(Clone)]
struct Principal {
    user: String,
    uid: Option<String>,
    groups: Vec<String>,
    extra: Value,
}

struct Session {
    token: String,
    created: Instant,
    access: Option<(Instant, Arc<Access>)>,
}

pub struct Auth {
    pub enabled: bool,
    pub secure_cookie: bool,
    kube: Option<Kube>,
    inventory: SharedInventory,
    sessions: Mutex<HashMap<String, Session>>,
    bearer: Mutex<HashMap<String, (Instant, Arc<Access>)>>,
}

impl Auth {
    pub fn new(
        enabled: bool,
        secure_cookie: bool,
        kube: Option<Kube>,
        inventory: SharedInventory,
    ) -> Self {
        Self {
            enabled,
            secure_cookie,
            kube,
            inventory,
            sessions: Mutex::new(HashMap::new()),
            bearer: Mutex::new(HashMap::new()),
        }
    }

    /// Validate a token and open a session. Returns the session id.
    pub async fn login(&self, token: &str) -> Result<(String, Arc<Access>)> {
        let access = self.review(token).await?;
        let id = random_id()?;
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, s| s.created.elapsed() < SESSION_TTL);
        sessions.insert(
            id.clone(),
            Session {
                token: token.to_string(),
                created: Instant::now(),
                access: Some((Instant::now(), Arc::clone(&access))),
            },
        );
        Ok((id, access))
    }

    pub fn logout(&self, session: &str) {
        self.sessions.lock().unwrap().remove(session);
    }

    /// Resolve the caller from a session cookie or bearer token.
    pub async fn resolve(
        &self,
        session: Option<&str>,
        bearer: Option<&str>,
    ) -> Option<Arc<Access>> {
        if !self.enabled {
            return Some(Arc::new(Access::all()));
        }
        if let Some(id) = session {
            let token = {
                let sessions = self.sessions.lock().unwrap();
                let s = sessions.get(id)?;
                if s.created.elapsed() >= SESSION_TTL {
                    None
                } else if let Some((at, access)) = &s.access {
                    if at.elapsed() < ACCESS_TTL {
                        return Some(Arc::clone(access));
                    }
                    Some(s.token.clone())
                } else {
                    Some(s.token.clone())
                }
            };
            let Some(token) = token else {
                self.logout(id);
                return None;
            };
            return match self.review(&token).await {
                Ok(access) => {
                    if let Some(s) = self.sessions.lock().unwrap().get_mut(id) {
                        s.access = Some((Instant::now(), Arc::clone(&access)));
                    }
                    Some(access)
                }
                Err(_) => {
                    self.logout(id);
                    None
                }
            };
        }
        let token = bearer?;
        if let Some((at, access)) = self.bearer.lock().unwrap().get(token) {
            if at.elapsed() < ACCESS_TTL {
                return Some(Arc::clone(access));
            }
        }
        let access = self.review(token).await.ok()?;
        let mut cache = self.bearer.lock().unwrap();
        cache.retain(|_, (at, _)| at.elapsed() < ACCESS_TTL);
        cache.insert(token.to_string(), (Instant::now(), Arc::clone(&access)));
        Some(access)
    }

    async fn review(&self, token: &str) -> Result<Arc<Access>> {
        let kube = self.kube.as_ref().context("no Kubernetes client")?;
        let review = kube
            .post(
                "/apis/authentication.k8s.io/v1/tokenreviews",
                &json!({
                    "apiVersion": "authentication.k8s.io/v1",
                    "kind": "TokenReview",
                    "spec": {"token": token},
                }),
            )
            .await?;
        if review
            .pointer("/status/authenticated")
            .and_then(|v| v.as_bool())
            != Some(true)
        {
            bail!("token is not authenticated");
        }
        let user = review
            .pointer("/status/user")
            .cloned()
            .unwrap_or(Value::Null);
        let principal = Principal {
            user: user
                .get("username")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            uid: user
                .get("uid")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            groups: user
                .get("groups")
                .and_then(|v| v.as_array())
                .map(|g| {
                    g.iter()
                        .filter_map(|s| s.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default(),
            extra: user.get("extra").cloned().unwrap_or(Value::Null),
        };
        let mut access = if can_list_pods(kube, &principal, None).await? {
            Access::all()
        } else {
            let namespaces = self.inventory.read().unwrap().namespaces.clone();
            let mut set = JoinSet::new();
            for ns in namespaces {
                let (kube, principal) = (kube.clone(), principal.clone());
                set.spawn(async move {
                    let ok = can_list_pods(&kube, &principal, Some(&ns))
                        .await
                        .unwrap_or(false);
                    (ns, ok)
                });
            }
            let mut allowed = Vec::new();
            while let Some(Ok((ns, ok))) = set.join_next().await {
                if ok {
                    allowed.push(ns);
                }
            }
            if allowed.is_empty() {
                bail!("{} cannot list pods in any namespace", principal.user);
            }
            Access::namespaces(allowed)
        };
        access.user = Some(principal.user);
        Ok(Arc::new(access))
    }
}

async fn can_list_pods(kube: &Kube, p: &Principal, namespace: Option<&str>) -> Result<bool> {
    let mut spec = json!({
        "user": p.user,
        "groups": p.groups,
        "resourceAttributes": {"verb": "list", "resource": "pods", "namespace": namespace.unwrap_or("")},
    });
    if let Some(uid) = &p.uid {
        spec["uid"] = json!(uid);
    }
    if p.extra.is_object() {
        spec["extra"] = p.extra.clone();
    }
    let resp = kube
        .post(
            "/apis/authorization.k8s.io/v1/subjectaccessreviews",
            &json!({
                "apiVersion": "authorization.k8s.io/v1",
                "kind": "SubjectAccessReview",
                "spec": spec,
            }),
        )
        .await?;
    Ok(resp.pointer("/status/allowed").and_then(|v| v.as_bool()) == Some(true))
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
        let auth = Auth::new(false, false, None, Default::default());
        assert!(auth.resolve(None, None).await.unwrap().all);
        let enabled = Auth::new(true, false, None, Default::default());
        assert!(enabled.resolve(None, None).await.is_none());
        assert!(enabled.resolve(Some("missing"), None).await.is_none());
    }
}
