use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use anyhow::Result;
use serde_json::Value;

use crate::bpf::{ServiceProgram, ServiceProgram6};
use crate::k8s::Client;
use crate::server::SharedState;

const PROTO_TCP: u8 = 6;
const PROTO_UDP: u8 = 17;

pub async fn sync_services(client: &Client, state: &SharedState) -> Result<()> {
    let services = client.get("/api/v1/services").await?;
    let slices = client
        .get("/apis/discovery.k8s.io/v1/endpointslices")
        .await?;
    let nodes = client.list_nodes().await?;
    let programmed = build_programs(&services, &slices, &nodes);
    let programmed6 = build_programs6(&services, &slices, &nodes);
    let node_ips = node_ips4(&nodes);
    let node_ips6 = node_v6_underlays(&nodes);
    let mut guard = state.lock().await;
    if let Some(dp) = guard.dataplane.as_mut() {
        dp.replace_node_ips(&node_ips)?;
        dp.replace_node_ips6(&node_ips6)?;
        dp.replace_services(&programmed)?;
        dp.replace_services6(&programmed6)?;
    }
    Ok(())
}

fn cluster_ips(svc: &Value) -> Vec<IpAddr> {
    let mut out = Vec::new();
    if let Some(ips) = svc.pointer("/spec/clusterIPs").and_then(|v| v.as_array()) {
        for ip in ips {
            if let Some(parsed) = ip.as_str().and_then(|s| s.parse().ok()) {
                out.push(parsed);
            }
        }
    }
    if out.is_empty() {
        if let Some(ip) = svc
            .pointer("/spec/clusterIP")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse().ok())
        {
            out.push(ip);
        }
    }
    out
}

fn build_programs6(services: &Value, slices: &Value, nodes: &Value) -> Vec<ServiceProgram6> {
    type SliceBackend = (Ipv6Addr, String, u16);
    let mut backends: HashMap<(String, String), Vec<SliceBackend>> = HashMap::new();
    if let Some(items) = slices.get("items").and_then(|v| v.as_array()) {
        for slice in items {
            if slice
                .pointer("/addressType")
                .and_then(|v| v.as_str())
                .unwrap_or("IPv4")
                != "IPv6"
            {
                continue;
            }
            let ns = slice
                .pointer("/metadata/namespace")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let svc = slice
                .pointer("/metadata/labels/kubernetes.io~1service-name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if ns.is_empty() || svc.is_empty() {
                continue;
            }
            let ports = slice_ports(slice);
            let mut ready_ips = Vec::new();
            if let Some(endpoints) = slice.get("endpoints").and_then(|v| v.as_array()) {
                for ep in endpoints {
                    let ready = ep
                        .pointer("/conditions/ready")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    if !ready {
                        continue;
                    }
                    if let Some(addrs) = ep.get("addresses").and_then(|v| v.as_array()) {
                        for addr in addrs {
                            if let Some(ip) = addr.as_str().and_then(|s| s.parse().ok()) {
                                ready_ips.push(ip);
                            }
                        }
                    }
                }
            }
            let entry = backends.entry((ns, svc)).or_default();
            for ip in ready_ips {
                for (name, port) in &ports {
                    entry.push((ip, name.clone(), *port));
                }
            }
        }
    }

    let mut out = Vec::new();
    let Some(items) = services.get("items").and_then(|v| v.as_array()) else {
        return out;
    };
    for svc in items {
        let mut vips: Vec<Ipv6Addr> = cluster_ips(svc)
            .into_iter()
            .filter_map(|ip| match ip {
                IpAddr::V6(v6) => Some(v6),
                IpAddr::V4(_) => None,
            })
            .collect();
        vips.extend(frontend_ips(svc).into_iter().filter_map(|ip| match ip {
            IpAddr::V6(v6) => Some(v6),
            IpAddr::V4(_) => None,
        }));
        vips.sort();
        vips.dedup();
        if vips.is_empty() && !has_node_port(svc) {
            continue;
        }
        let ns = svc
            .pointer("/metadata/namespace")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let name = svc
            .pointer("/metadata/name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let Some(ports) = svc.pointer("/spec/ports").and_then(|v| v.as_array()) else {
            continue;
        };
        let slice_backends = backends
            .get(&(ns.to_string(), name.to_string()))
            .cloned()
            .unwrap_or_default();
        for port in ports {
            let proto = match port
                .get("protocol")
                .and_then(|v| v.as_str())
                .unwrap_or("TCP")
            {
                "UDP" => PROTO_UDP,
                _ => PROTO_TCP,
            };
            let Some(svc_port) = port.get("port").and_then(|v| v.as_u64()) else {
                continue;
            };
            let port_name = port
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let target = port
                .get("targetPort")
                .and_then(|v| v.as_u64())
                .unwrap_or(svc_port) as u16;
            let mut selected = Vec::new();
            for (ip, slice_name, slice_port) in &slice_backends {
                if (!port_name.is_empty() && slice_name == &port_name)
                    || slice_name.is_empty()
                    || port_name.is_empty()
                {
                    selected.push((*ip, *slice_port));
                }
            }
            if selected.is_empty() {
                for (ip, _, _) in &slice_backends {
                    selected.push((*ip, target));
                }
            }
            selected.sort();
            selected.dedup();
            if selected.is_empty() {
                continue;
            }
            for vip in &vips {
                out.push(ServiceProgram6 {
                    vip: *vip,
                    port: svc_port as u16,
                    proto,
                    id: service_id6(*vip, svc_port as u16, proto),
                    backends: selected.clone(),
                });
            }
            if let Some(node_port) = port.get("nodePort").and_then(|v| v.as_u64()) {
                for node_ip in node_ips6(nodes) {
                    out.push(ServiceProgram6 {
                        vip: node_ip,
                        port: node_port as u16,
                        proto,
                        id: service_id6(node_ip, node_port as u16, proto),
                        backends: selected.clone(),
                    });
                }
            }
        }
    }
    out
}

fn service_id6(vip: Ipv6Addr, port: u16, proto: u8) -> u32 {
    let o = vip.octets();
    let mut hash = u32::from_be_bytes([o[0], o[1], o[2], o[3]])
        ^ u32::from_be_bytes([o[12], o[13], o[14], o[15]])
        ^ ((port as u32) << 16)
        ^ proto as u32;
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x7feb_352d);
    hash ^= hash >> 15;
    if hash == 0 {
        1
    } else {
        hash
    }
}

fn build_programs(services: &Value, slices: &Value, nodes: &Value) -> Vec<ServiceProgram> {
    type SliceBackend = (Ipv4Addr, String, u16);
    let mut backends: HashMap<(String, String), Vec<SliceBackend>> = HashMap::new();
    if let Some(items) = slices.get("items").and_then(|v| v.as_array()) {
        for slice in items {
            if slice
                .pointer("/addressType")
                .and_then(|v| v.as_str())
                .unwrap_or("IPv4")
                != "IPv4"
            {
                continue;
            }
            let ns = slice
                .pointer("/metadata/namespace")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let svc = slice
                .pointer("/metadata/labels/kubernetes.io~1service-name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if ns.is_empty() || svc.is_empty() {
                continue;
            }
            let ports = slice_ports(slice);
            let mut ready_ips = Vec::new();
            if let Some(endpoints) = slice.get("endpoints").and_then(|v| v.as_array()) {
                for ep in endpoints {
                    let ready = ep
                        .pointer("/conditions/ready")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    if !ready {
                        continue;
                    }
                    if let Some(addrs) = ep.get("addresses").and_then(|v| v.as_array()) {
                        for addr in addrs {
                            if let Some(ip) = addr.as_str().and_then(|s| s.parse().ok()) {
                                ready_ips.push(ip);
                            }
                        }
                    }
                }
            }
            let entry = backends.entry((ns, svc)).or_default();
            for ip in ready_ips {
                for (name, port) in &ports {
                    entry.push((ip, name.clone(), *port));
                }
            }
        }
    }

    let mut out = Vec::new();
    let Some(items) = services.get("items").and_then(|v| v.as_array()) else {
        return out;
    };
    for svc in items {
        let cluster_ip = svc
            .pointer("/spec/clusterIP")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if cluster_ip == "None" {
            continue;
        }
        let mut vips: Vec<Ipv4Addr> = cluster_ips(svc)
            .into_iter()
            .filter_map(|ip| match ip {
                IpAddr::V4(v4) => Some(v4),
                IpAddr::V6(_) => None,
            })
            .collect();
        vips.extend(frontend_ips(svc).into_iter().filter_map(|ip| match ip {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(_) => None,
        }));
        vips.sort();
        vips.dedup();
        if vips.is_empty() && !has_node_port(svc) {
            continue;
        }
        let ns = svc
            .pointer("/metadata/namespace")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let name = svc
            .pointer("/metadata/name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let Some(ports) = svc.pointer("/spec/ports").and_then(|v| v.as_array()) else {
            continue;
        };
        let slice_backends = backends
            .get(&(ns.to_string(), name.to_string()))
            .cloned()
            .unwrap_or_default();
        for port in ports {
            let proto = match port
                .get("protocol")
                .and_then(|v| v.as_str())
                .unwrap_or("TCP")
            {
                "UDP" => PROTO_UDP,
                _ => PROTO_TCP,
            };
            let Some(svc_port) = port.get("port").and_then(|v| v.as_u64()) else {
                continue;
            };
            let port_name = port
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let target = port
                .get("targetPort")
                .and_then(|v| v.as_u64())
                .unwrap_or(svc_port) as u16;
            let mut selected = Vec::new();
            for (ip, slice_name, slice_port) in &slice_backends {
                if (!port_name.is_empty() && slice_name == &port_name)
                    || slice_name.is_empty()
                    || port_name.is_empty()
                {
                    selected.push((*ip, *slice_port));
                }
            }
            if selected.is_empty() {
                for (ip, _, _) in &slice_backends {
                    selected.push((*ip, target));
                }
            }
            selected.sort();
            selected.dedup();
            if selected.is_empty() {
                continue;
            }
            for vip in &vips {
                out.push(ServiceProgram {
                    vip: *vip,
                    port: svc_port as u16,
                    proto,
                    id: service_id(*vip, svc_port as u16, proto),
                    backends: selected.clone(),
                });
            }
            if let Some(node_port) = port.get("nodePort").and_then(|v| v.as_u64()) {
                for node_ip in node_ips4(nodes) {
                    out.push(ServiceProgram {
                        vip: node_ip,
                        port: node_port as u16,
                        proto,
                        id: service_id(node_ip, node_port as u16, proto),
                        backends: selected.clone(),
                    });
                }
            }
        }
    }
    out
}

fn frontend_ips(svc: &Value) -> Vec<IpAddr> {
    let mut out = Vec::new();
    if let Some(items) = svc
        .pointer("/status/loadBalancer/ingress")
        .and_then(|v| v.as_array())
    {
        for item in items {
            if let Some(ip) = item
                .get("ip")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse().ok())
            {
                out.push(ip);
            }
        }
    }
    if let Some(items) = svc.pointer("/spec/externalIPs").and_then(|v| v.as_array()) {
        for item in items {
            if let Some(ip) = item.as_str().and_then(|s| s.parse().ok()) {
                out.push(ip);
            }
        }
    }
    if let Some(ip) = svc
        .pointer("/spec/loadBalancerIP")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse().ok())
    {
        out.push(ip);
    }
    out
}

fn has_node_port(svc: &Value) -> bool {
    matches!(
        svc.pointer("/spec/type").and_then(|v| v.as_str()),
        Some("NodePort" | "LoadBalancer")
    )
}

fn node_ips4(nodes: &Value) -> Vec<Ipv4Addr> {
    node_internal_ips(nodes)
        .into_iter()
        .filter_map(|ip| match ip {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(_) => None,
        })
        .collect()
}

fn node_ips6(nodes: &Value) -> Vec<Ipv6Addr> {
    node_internal_ips(nodes)
        .into_iter()
        .filter_map(|ip| match ip {
            IpAddr::V6(v6) => Some(v6),
            IpAddr::V4(_) => None,
        })
        .collect()
}

fn node_v6_underlays(nodes: &Value) -> Vec<(Ipv6Addr, Ipv4Addr)> {
    let mut out = Vec::new();
    let Some(items) = nodes.get("items").and_then(|v| v.as_array()) else {
        return out;
    };
    for node in items {
        let mut v4 = None;
        let mut v6s = Vec::new();
        if let Some(addrs) = node.pointer("/status/addresses").and_then(|v| v.as_array()) {
            for addr in addrs {
                if addr.get("type").and_then(|v| v.as_str()) != Some("InternalIP") {
                    continue;
                }
                match addr
                    .get("address")
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.parse::<IpAddr>().ok())
                {
                    Some(IpAddr::V4(ip)) if v4.is_none() => v4 = Some(ip),
                    Some(IpAddr::V6(ip)) => v6s.push(ip),
                    _ => {}
                }
            }
        }
        if let Some(underlay) = v4 {
            for ip6 in v6s {
                out.push((ip6, underlay));
            }
        }
    }
    out
}

fn node_internal_ips(nodes: &Value) -> Vec<IpAddr> {
    let mut out = Vec::new();
    let Some(items) = nodes.get("items").and_then(|v| v.as_array()) else {
        return out;
    };
    for node in items {
        if let Some(addrs) = node.pointer("/status/addresses").and_then(|v| v.as_array()) {
            for addr in addrs {
                if addr.get("type").and_then(|v| v.as_str()) != Some("InternalIP") {
                    continue;
                }
                if let Some(ip) = addr
                    .get("address")
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.parse().ok())
                {
                    out.push(ip);
                }
            }
        }
    }
    out
}

fn slice_ports(slice: &Value) -> Vec<(String, u16)> {
    slice
        .get("ports")
        .and_then(|v| v.as_array())
        .map(|ports| {
            ports
                .iter()
                .filter_map(|p| {
                    let port = p.get("port").and_then(|v| v.as_u64())? as u16;
                    let name = p
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    Some((name, port))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn service_id(vip: Ipv4Addr, port: u16, proto: u8) -> u32 {
    let mut hash = u32::from(vip) ^ ((port as u32) << 16) ^ proto as u32;
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x7feb_352d);
    hash ^= hash >> 15;
    if hash == 0 {
        1
    } else {
        hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn programs_clusterip_loadbalancer_and_nodeport() {
        let services = json!({
            "items": [{
                "metadata": {"namespace": "default", "name": "web"},
                "spec": {
                    "type": "LoadBalancer",
                    "clusterIP": "10.96.0.10",
                    "clusterIPs": ["10.96.0.10"],
                    "ports": [{"port": 80, "targetPort": 8080, "protocol": "TCP", "nodePort": 30080}]
                },
                "status": {"loadBalancer": {"ingress": [{"ip": "172.18.0.240"}]}}
            }]
        });
        let slices = json!({
            "items": [{
                "addressType": "IPv4",
                "metadata": {
                    "namespace": "default",
                    "labels": {"kubernetes.io/service-name": "web"}
                },
                "ports": [{"name": "", "port": 8080}],
                "endpoints": [{"addresses": ["10.244.1.8"], "conditions": {"ready": true}}]
            }]
        });
        let nodes = json!({
            "items": [{
                "status": {"addresses": [{"type": "InternalIP", "address": "172.18.0.3"}]}
            }]
        });
        let programmed = build_programs(&services, &slices, &nodes);
        let keys: Vec<(Ipv4Addr, u16)> = programmed.iter().map(|s| (s.vip, s.port)).collect();
        assert!(keys.contains(&("10.96.0.10".parse().unwrap(), 80)));
        assert!(keys.contains(&("172.18.0.240".parse().unwrap(), 80)));
        assert!(keys.contains(&("172.18.0.3".parse().unwrap(), 30080)));
    }
}
