use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result};
use pertisk_api::{
    condition, endpoint_path, endpoint_status_path, endpoints_path, identity_hash,
    is_datapath_ready, node_path, node_status_path, nodes_path, validate_cluster_spec, KcniCluster,
    KcniClusterStatus, KcniEndpointStatus, KcniNodeStatus, CLUSTER_NAME, GROUP, VERSION,
};
use pertisk_common::POLICY_FLAG_EGRESS;
use pertisk_common::POLICY_FLAG_INGRESS;
use serde_json::{json, Value};
use tracing::{info, warn};

use crate::k8s::Client;
use crate::server::SharedState;

pub async fn apply_cluster_if_present(
    client: &Client,
    cfg: &mut pertisk_common::Config,
) -> Result<i64> {
    let Some(value) = client.get_optional(&pertisk_api::cluster_path()).await? else {
        info!("KcniCluster/default is absent; using ConfigMap fallback");
        return Ok(0);
    };
    let cluster: KcniCluster = serde_json::from_value(value).context("decode KcniCluster")?;
    if cluster.metadata.name != CLUSTER_NAME {
        anyhow::bail!("KcniCluster must be named {CLUSTER_NAME}");
    }
    match validate_cluster_spec(&cluster.spec) {
        Ok(()) => {
            apply_spec(cfg, &cluster.spec);
            info!(
                generation = cluster.metadata.generation,
                cluster_cidr = %cfg.cluster_cidr,
                masquerade = cfg.masquerade,
                mtu = cfg.mtu,
                "applied KcniCluster spec"
            );
            Ok(cluster.metadata.generation)
        }
        Err(err) => {
            warn!(error = %err, "KcniCluster spec rejected; keeping last good config");
            Ok(0)
        }
    }
}

fn apply_spec(cfg: &mut pertisk_common::Config, spec: &pertisk_api::KcniClusterSpec) {
    cfg.cluster_cidr = spec.cluster_cidr.clone();
    cfg.cluster_cidr_v6 = spec.cluster_cidrv6.clone();
    cfg.ipv4_enabled = spec.ipv4.enabled;
    cfg.ipv6_enabled = spec.ipv6.enabled;
    cfg.masquerade = spec.masquerade;
    cfg.l2_announcements = spec.l2_announcements;
    if spec.mtu != 0 {
        cfg.mtu = spec.mtu as u16;
    }
}

pub fn spawn(client: Client, state: SharedState) {
    let watch_client = client.clone();
    let watch_state = state.clone();
    tokio::spawn(async move {
        loop {
            if let Err(err) = watch_cluster(watch_client.clone(), watch_state.clone()).await {
                warn!(error = %err, "KcniCluster watch ended");
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
    tokio::spawn(async move {
        loop {
            if let Err(err) = publish_node(&client, &state).await {
                warn!(error = %err, "KcniNode publish failed");
            }
            if let Err(err) = republish_endpoints(&client, &state).await {
                warn!(error = %err, "KcniEndpoint republish failed");
            }
            if let Err(err) = gc_nodes(&client, &state).await {
                warn!(error = %err, "KcniNode GC failed");
            }
            if let Err(err) = publish_cluster_status(&client, &state).await {
                warn!(error = %err, "KcniCluster status publish failed");
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}

async fn watch_cluster(client: Client, state: SharedState) -> Result<()> {
    let Some(current) = client.get_optional(&pertisk_api::cluster_path()).await? else {
        tokio::time::sleep(Duration::from_secs(5)).await;
        return Ok(());
    };
    let rv = current
        .pointer("/metadata/resourceVersion")
        .and_then(|v| v.as_str())
        .unwrap_or("0");
    crate::k8s::watch_loop(
        &client,
        &format!(
            "/apis/{GROUP}/{VERSION}/{}?watch=true&fieldSelector=metadata.name={CLUSTER_NAME}&resourceVersion={rv}",
            pertisk_api::CLUSTER_PLURAL
        ),
        |event| {
            let client = client.clone();
            let state = state.clone();
            async move {
                if matches!(
                    event.get("type").and_then(|v| v.as_str()),
                    Some("ADDED" | "MODIFIED")
                ) {
                    apply_live_cluster(&client, &state).await?;
                }
                Ok(())
            }
        },
    )
    .await
}

async fn apply_live_cluster(client: &Client, state: &SharedState) -> Result<()> {
    let mut cfg = {
        let guard = state.lock().await;
        guard.cfg.clone()
    };
    let generation = apply_cluster_if_present(client, &mut cfg).await?;
    if generation == 0 {
        return Ok(());
    }
    let mut guard = state.lock().await;
    guard.cfg.cluster_cidr = cfg.cluster_cidr;
    guard.cfg.masquerade = cfg.masquerade;
    guard.cfg.l2_announcements = cfg.l2_announcements;
    if cfg.mtu != 0 {
        guard.cfg.mtu = cfg.mtu;
    }
    let applied = guard.cfg.clone();
    if let Some(dp) = guard.dataplane.as_mut() {
        dp.apply_config(&applied)?;
    }
    Ok(())
}

pub async fn publish_node(client: &Client, state: &SharedState) -> Result<()> {
    let (name, status) = node_status(client, state).await?;
    ensure_named(client, &node_path(&name), &name, None).await?;
    client
        .patch_json(
            &node_status_path(&name),
            &json!({
                "apiVersion": format!("{GROUP}/{VERSION}"),
                "kind": "KcniNode",
                "metadata": { "name": name },
                "status": status,
            }),
        )
        .await?;
    Ok(())
}

async fn node_status(client: &Client, state: &SharedState) -> Result<(String, KcniNodeStatus)> {
    let guard = state.lock().await;
    let name = guard.cfg.node_name.clone();
    let attached = guard
        .dataplane
        .as_ref()
        .map(|dp| dp.programs_attached())
        .unwrap_or(false);
    let endpoint_count = guard.ipam.allocations().count() as i32;
    let pod_cidr = guard.cfg.pod_cidr.clone();
    let pod_cidr_v6 = guard.cfg.pod_cidr_v6.clone();
    drop(guard);
    let node = client.get_node(&name).await?;
    let internal = crate::k8s::node_internal_ip_str(&node).unwrap_or_default();
    let mut internal_ips = node_internal_ips(&node);
    if internal_ips.is_empty() && !internal.is_empty() {
        internal_ips.push(internal.clone());
    }
    let mut pod_cidrs = vec![pod_cidr.clone()];
    if !pod_cidr_v6.is_empty() {
        pod_cidrs.push(pod_cidr_v6);
    }
    let generation = client
        .get_optional(&pertisk_api::cluster_path())
        .await?
        .and_then(|v| v.pointer("/metadata/generation").and_then(|g| g.as_i64()))
        .unwrap_or(0);
    let ready = attached && !pod_cidr.is_empty();
    Ok((
        name,
        KcniNodeStatus {
            pod_cidr: pod_cidr.clone(),
            pod_cidrs,
            internal_ip: internal.clone(),
            internal_ips,
            overlay_ip: internal,
            endpoint_count,
            programs_attached: attached,
            observed_generation: generation,
            conditions: vec![condition(
                "DatapathReady",
                ready,
                if ready {
                    "ProgramsAttached"
                } else {
                    "NotReady"
                },
                "",
            )],
        },
    ))
}

pub async fn publish_endpoint(
    client: &Client,
    state: &SharedState,
    namespace: &str,
    name: &str,
) -> Result<()> {
    if namespace.is_empty() || name.is_empty() {
        return Ok(());
    }
    let alloc = {
        let guard = state.lock().await;
        let found = guard
            .ipam
            .allocations()
            .find(|a| a.pod_namespace == namespace && a.pod_name == name)
            .cloned();
        found
    };
    let Some(alloc) = alloc else {
        return Ok(());
    };
    let pod = client
        .get(&format!("/api/v1/namespaces/{namespace}/pods/{name}"))
        .await
        .ok();
    let uid = pod
        .as_ref()
        .and_then(|p| p.pointer("/metadata/uid"))
        .and_then(|v| v.as_str())
        .unwrap_or(&alloc.pod_uid)
        .to_string();
    let labels = pod_labels(pod.as_ref());
    let flags = {
        let guard = state.lock().await;
        guard
            .dataplane
            .as_ref()
            .and_then(|dp| dp.policy_endpoints().ok())
            .and_then(|eps| {
                eps.into_iter()
                    .find(|(ip, _)| *ip == alloc.ip)
                    .map(|(_, f)| f)
            })
            .unwrap_or(0)
    };
    let node = {
        let guard = state.lock().await;
        guard.cfg.node_name.clone()
    };
    let mut pod_ips = vec![alloc.ip.to_string()];
    if let Some(ip6) = alloc.ip6 {
        pod_ips.push(ip6.to_string());
    }
    let status = KcniEndpointStatus {
        pod_ip: alloc.ip.to_string(),
        pod_ips,
        node,
        mac: fmt_mac(alloc.pod_mac),
        host_if_name: pertisk_common::naming::host_veth_name(&alloc.container_id, &alloc.ifname),
        identity: identity_hash(namespace, &labels),
        policy: pertisk_api::EndpointPolicy {
            ingress: if flags & POLICY_FLAG_INGRESS != 0 {
                "Enabled".into()
            } else {
                "Disabled".into()
            },
            egress: if flags & POLICY_FLAG_EGRESS != 0 {
                "Enabled".into()
            } else {
                "Disabled".into()
            },
        },
        conditions: vec![condition("Ready", true, "Programmed", "")],
    };
    ensure_named(
        client,
        &endpoint_path(namespace, name),
        name,
        Some((namespace, uid.as_str())),
    )
    .await?;
    client
        .patch_json(
            &endpoint_status_path(namespace, name),
            &json!({
                "apiVersion": format!("{GROUP}/{VERSION}"),
                "kind": "KcniEndpoint",
                "metadata": { "name": name, "namespace": namespace },
                "status": status,
            }),
        )
        .await?;
    Ok(())
}

pub async fn delete_endpoint(client: &Client, namespace: &str, name: &str) -> Result<()> {
    if namespace.is_empty() || name.is_empty() {
        return Ok(());
    }
    client.delete(&endpoint_path(namespace, name)).await
}

async fn republish_endpoints(client: &Client, state: &SharedState) -> Result<()> {
    let pods: Vec<(String, String)> = {
        let guard = state.lock().await;
        guard
            .ipam
            .allocations()
            .filter(|a| !a.pod_namespace.is_empty() && !a.pod_name.is_empty())
            .map(|a| (a.pod_namespace.clone(), a.pod_name.clone()))
            .collect()
    };
    for (ns, name) in pods {
        if let Err(err) = publish_endpoint(client, state, &ns, &name).await {
            warn!(error = %err, ns, name, "KcniEndpoint publish retry failed");
        }
    }
    Ok(())
}

async fn gc_nodes(client: &Client, state: &SharedState) -> Result<()> {
    let Some(list) = client.get_optional(&nodes_path()).await? else {
        return Ok(());
    };
    let live = client.list_nodes().await?;
    let live_names: Vec<String> = live
        .get("items")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|n| n.pointer("/metadata/name")?.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if let Some(items) = list.get("items").and_then(|v| v.as_array()) {
        for item in items {
            let name = item
                .pointer("/metadata/name")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if !name.is_empty() && !live_names.iter().any(|n| n == name) {
                client.delete(&node_path(name)).await?;
            }
        }
    }
    let _ = state;
    Ok(())
}

async fn publish_cluster_status(client: &Client, state: &SharedState) -> Result<()> {
    let Some(cluster) = client.get_optional(&pertisk_api::cluster_path()).await? else {
        return Ok(());
    };
    let local = {
        let guard = state.lock().await;
        guard.cfg.node_name.clone()
    };
    let nodes = client.list_nodes().await?;
    let mut names: Vec<String> = nodes
        .get("items")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|n| n.pointer("/metadata/name")?.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    if names.first().map(|n| n.as_str()) != Some(local.as_str()) {
        return Ok(());
    }
    let knodes = client
        .get_optional(&nodes_path())
        .await?
        .unwrap_or(json!({"items":[]}));
    let mut ready = 0;
    if let Some(items) = knodes.get("items").and_then(|v| v.as_array()) {
        for item in items {
            if let Ok(status) = serde_json::from_value::<KcniNodeStatus>(
                item.get("status").cloned().unwrap_or(Value::Null),
            ) {
                if is_datapath_ready(&status) {
                    ready += 1;
                }
            }
        }
    }
    let desired = names.len() as i32;
    let generation = cluster
        .pointer("/metadata/generation")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let spec_ok = cluster
        .get("spec")
        .cloned()
        .and_then(|s| serde_json::from_value::<pertisk_api::KcniClusterSpec>(s).ok())
        .map(|s| validate_cluster_spec(&s).is_ok())
        .unwrap_or(false);
    let status = KcniClusterStatus {
        observed_generation: generation,
        ready_nodes: ready,
        desired_nodes: desired,
        conditions: vec![
            condition(
                "ConfigAccepted",
                spec_ok,
                if spec_ok { "Valid" } else { "Invalid" },
                "",
            ),
            condition(
                "Ready",
                spec_ok && ready == desired && desired > 0,
                if ready == desired {
                    "AllAgentsReady"
                } else {
                    "AgentsNotReady"
                },
                "",
            ),
        ],
    };
    client
        .patch_json(
            &pertisk_api::cluster_status_path(),
            &json!({
                "apiVersion": format!("{GROUP}/{VERSION}"),
                "kind": "KcniCluster",
                "metadata": { "name": CLUSTER_NAME },
                "status": status,
            }),
        )
        .await?;
    Ok(())
}

async fn ensure_named(
    client: &Client,
    path: &str,
    name: &str,
    namespaced: Option<(&str, &str)>,
) -> Result<()> {
    if client.get_optional(path).await?.is_some() {
        return Ok(());
    }
    let mut meta = json!({ "name": name });
    let kind = if namespaced.is_some() {
        "KcniEndpoint"
    } else {
        "KcniNode"
    };
    if let Some((namespace, uid)) = namespaced {
        meta["namespace"] = json!(namespace);
        if !uid.is_empty() {
            meta["ownerReferences"] = json!([{
                "apiVersion": "v1",
                "kind": "Pod",
                "name": name,
                "uid": uid,
                "controller": true,
                "blockOwnerDeletion": false
            }]);
        }
        client
            .post_json(
                &endpoints_path(namespace),
                &json!({
                    "apiVersion": format!("{GROUP}/{VERSION}"),
                    "kind": kind,
                    "metadata": meta,
                }),
            )
            .await?;
    } else {
        client
            .post_json(
                &nodes_path(),
                &json!({
                    "apiVersion": format!("{GROUP}/{VERSION}"),
                    "kind": kind,
                    "metadata": meta,
                    "spec": {},
                }),
            )
            .await?;
    }
    Ok(())
}

fn pod_labels(pod: Option<&Value>) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::new();
    if let Some(map) = pod
        .and_then(|p| p.pointer("/metadata/labels"))
        .and_then(|v| v.as_object())
    {
        for (k, v) in map {
            if let Some(val) = v.as_str() {
                labels.insert(k.clone(), val.to_string());
            }
        }
    }
    labels
}

fn fmt_mac(mac: [u8; 6]) -> String {
    format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    )
}

fn node_internal_ips(node: &Value) -> Vec<String> {
    node.pointer("/status/addresses")
        .and_then(|v| v.as_array())
        .map(|addrs| {
            addrs
                .iter()
                .filter_map(|addr| {
                    let typ = addr.get("type").and_then(|v| v.as_str())?;
                    let ip = addr.get("address").and_then(|v| v.as_str())?;
                    if typ == "InternalIP" {
                        Some(ip.to_string())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub async fn mark_node_not_ready(client: &Client, node_name: &str) -> Result<()> {
    if client.get_optional(&node_path(node_name)).await?.is_none() {
        return Ok(());
    }
    client
        .patch_json(
            &node_status_path(node_name),
            &json!({
                "status": {
                    "programsAttached": false,
                    "conditions": [condition("DatapathReady", false, "Shutdown", "")]
                }
            }),
        )
        .await?;
    Ok(())
}
