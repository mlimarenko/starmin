//! Read-only native cluster-node leases. These are recorded registry entries, not a live
//! check that a peer node is reachable.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::{
    error::{AppError, AppResult},
    stalwart::Stalwart,
};

const CLUSTER_NODE_OBJECT: &str = "ClusterNode";
const CLUSTER_NODE_PROPERTIES: &[&str] = &["nodeId", "hostname", "lastRenewal", "status"];
const MAX_CLUSTER_NODES: usize = 1_000;
const MAX_HOSTNAME_LENGTH: usize = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ClusterNodeStatus {
    Active,
    Stale,
    Inactive,
}

impl ClusterNodeStatus {
    fn from_native(value: &Value) -> AppResult<Self> {
        match value.as_str() {
            Some("active") => Ok(Self::Active),
            Some("stale") => Ok(Self::Stale),
            Some("inactive") => Ok(Self::Inactive),
            _ => Err(AppError::upstream(
                "native cluster node status is not supported",
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClusterNodeView {
    #[schema(maximum = 65535)]
    pub(crate) node_id: u16,
    pub(crate) hostname: String,
    pub(crate) last_renewal: DateTime<Utc>,
    pub(crate) status: ClusterNodeStatus,
}

impl ClusterNodeView {
    fn from_native(value: &Value) -> AppResult<Self> {
        let invalid = || AppError::upstream("native cluster node projection invalid");
        let node_id = value["nodeId"]
            .as_u64()
            .and_then(|node_id| u16::try_from(node_id).ok())
            .ok_or_else(invalid)?;
        let hostname = value["hostname"]
            .as_str()
            .filter(|hostname| !hostname.is_empty() && hostname.len() <= MAX_HOSTNAME_LENGTH)
            .ok_or_else(invalid)?
            .to_owned();
        let last_renewal = value["lastRenewal"]
            .as_str()
            .ok_or_else(invalid)?
            .parse()
            .map_err(|_| invalid())?;
        let status = ClusterNodeStatus::from_native(&value["status"])?;
        Ok(Self {
            node_id,
            hostname,
            last_renewal,
            status,
        })
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClusterView {
    pub(crate) nodes: Vec<ClusterNodeView>,
}

pub(crate) async fn read(stalwart: &Stalwart) -> AppResult<ClusterView> {
    let native = stalwart
        .manage_bounded(
            &format!("x:{CLUSTER_NODE_OBJECT}/get"),
            json!({"properties": CLUSTER_NODE_PROPERTIES}),
        )
        .await?;
    project(&native)
}

fn project(native: &Value) -> AppResult<ClusterView> {
    let invalid = || AppError::upstream("native cluster node response invalid");
    if native
        .get("notFound")
        .and_then(Value::as_array)
        .is_none_or(|ids| !ids.is_empty())
    {
        return Err(invalid());
    }
    let list = native
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    if list.len() > MAX_CLUSTER_NODES {
        return Err(AppError::upstream(
            "native cluster node count exceeds the bounded page",
        ));
    }
    let mut seen = HashSet::with_capacity(list.len());
    let mut nodes = Vec::with_capacity(list.len());
    for value in list {
        let node = ClusterNodeView::from_native(value)?;
        if !seen.insert(node.node_id) {
            return Err(invalid());
        }
        nodes.push(node);
    }
    nodes.sort_by_key(|node| node.node_id);
    Ok(ClusterView { nodes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(node_id: u64) -> Value {
        json!({
            "id": "opaque",
            "nodeId": node_id,
            "hostname": "node.example.org",
            "lastRenewal": "2026-01-01T00:00:00Z",
            "status": "active"
        })
    }

    #[test]
    fn projection_keeps_the_four_official_fields_and_sorts_by_node() {
        let view = project(&json!({"list": [node(1), node(0)], "notFound": []})).unwrap();
        assert_eq!(
            view.nodes
                .iter()
                .map(|node| node.node_id)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert_eq!(view.nodes[0].hostname, "node.example.org");
        assert_eq!(view.nodes[0].status, ClusterNodeStatus::Active);
        assert_eq!(
            view.nodes[0].last_renewal,
            "2026-01-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap()
        );
    }

    #[test]
    fn projection_rejects_duplicate_nodes_and_unexpected_not_found() {
        assert!(project(&json!({"list": [node(1), node(1)], "notFound": []})).is_err());
        assert!(project(&json!({"list": [], "notFound": ["opaque"]})).is_err());
        assert!(project(&json!({"list": [], "notFound": null})).is_err());
        assert!(project(&json!({"notFound": []})).is_err());
    }

    #[test]
    fn projection_rejects_unbounded_or_unsupported_native_values() {
        for (field, replacement) in [
            ("nodeId", json!(-1)),
            ("nodeId", json!(u64::from(u16::MAX) + 1)),
            ("nodeId", json!("1")),
            ("hostname", json!("")),
            ("hostname", json!("x".repeat(MAX_HOSTNAME_LENGTH + 1))),
            ("lastRenewal", json!("not-a-date")),
            ("status", json!("unknown")),
        ] {
            let mut value = node(1);
            value[field] = replacement;
            assert!(ClusterNodeView::from_native(&value).is_err(), "{field}");
        }
    }

    #[test]
    fn status_uses_the_native_lowercase_wire_values() {
        for (wire, status) in [
            ("active", ClusterNodeStatus::Active),
            ("stale", ClusterNodeStatus::Stale),
            ("inactive", ClusterNodeStatus::Inactive),
        ] {
            assert_eq!(
                ClusterNodeStatus::from_native(&json!(wire)).unwrap(),
                status
            );
        }
    }
}
