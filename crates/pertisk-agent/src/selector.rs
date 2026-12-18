use std::collections::BTreeMap;

use serde_json::Value;

pub fn object_labels(obj: &Value) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::new();
    if let Some(map) = obj.pointer("/metadata/labels").and_then(|v| v.as_object()) {
        for (k, v) in map {
            if let Some(val) = v.as_str() {
                labels.insert(k.clone(), val.to_string());
            }
        }
    }
    labels
}

pub fn selector_matches(selector: &Value, labels: &BTreeMap<String, String>) -> bool {
    if selector.is_null() {
        return true;
    }
    if let Some(match_labels) = selector.get("matchLabels").and_then(|v| v.as_object()) {
        for (k, v) in match_labels {
            let Some(want) = v.as_str() else {
                return false;
            };
            if labels.get(k).map(|s| s.as_str()) != Some(want) {
                return false;
            }
        }
    }
    if let Some(exprs) = selector.get("matchExpressions").and_then(|v| v.as_array()) {
        for expr in exprs {
            if !expression_matches(expr, labels) {
                return false;
            }
        }
    }
    true
}

fn expression_matches(expr: &Value, labels: &BTreeMap<String, String>) -> bool {
    let key = expr.get("key").and_then(|v| v.as_str()).unwrap_or_default();
    let op = expr
        .get("operator")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let values: Vec<&str> = expr
        .get("values")
        .and_then(|v| v.as_array())
        .map(|items| items.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    match op {
        "In" => labels
            .get(key)
            .map(|v| values.iter().any(|want| want == v))
            .unwrap_or(false),
        "NotIn" => labels
            .get(key)
            .map(|v| values.iter().all(|want| want != v))
            .unwrap_or(true),
        "Exists" => labels.contains_key(key),
        "DoesNotExist" => !labels.contains_key(key),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_selector_matches() {
        let labels = BTreeMap::new();
        assert!(selector_matches(&json!({}), &labels));
    }

    #[test]
    fn does_not_exist_excludes_control_plane() {
        let selector = json!({
            "matchExpressions": [{
                "key": "node-role.kubernetes.io/control-plane",
                "operator": "DoesNotExist"
            }]
        });
        let mut worker = BTreeMap::new();
        worker.insert("kubernetes.io/os".into(), "linux".into());
        assert!(selector_matches(&selector, &worker));
        worker.insert("node-role.kubernetes.io/control-plane".into(), "".into());
        assert!(!selector_matches(&selector, &worker));
    }
}
