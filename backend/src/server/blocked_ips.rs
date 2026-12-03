//! Native blocked IP registry reads and guarded, single-attempt removal.

use std::{collections::HashSet, net::IpAddr};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use super::operations::{ServerAction, ServerActionRequest, native_id};
use crate::{
    error::{AppError, AppResult},
    stalwart::Stalwart,
};

const PAGE: usize = 250;
const MAX_ITEMS: usize = 10_000;
const PROPERTIES: &[&str] = &["address", "reason", "createdAt", "expiresAt"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct BlockedIpView {
    pub(crate) id: String,
    pub(crate) address: String,
    pub(crate) reason: String,
    pub(crate) created_at: String,
    #[serde(deserialize_with = "required_optional")]
    #[schema(required = true)]
    pub(crate) expires_at: Option<String>,
}

fn required_optional<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Option::<String>::deserialize(d)
}

#[derive(Serialize, ToSchema)]
pub(crate) struct BlockedIps {
    pub(crate) items: Vec<BlockedIpView>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnblockRequest {
    pub(crate) confirm_address: String,
    pub(crate) expected: BlockedIpView,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct UnblockResult {
    pub(crate) id: String,
    pub(crate) unblocked: bool,
}

fn malformed() -> AppError {
    AppError::upstream("Malformed native blocked IP response")
}
fn stale() -> AppError {
    AppError::conflict(
        "server.blocked_ip_stale",
        "Blocked IP changed or no longer exists; refresh before acting",
    )
}
fn unknown() -> AppError {
    AppError::conflict(
        "server.blocked_ip_destroy_unknown",
        "Removal outcome is unknown; inspect registry and runtime before retrying",
    )
}
fn reload_unknown() -> AppError {
    AppError::conflict(
        "server.blocked_ip_reload_unknown",
        "Registry entry was removed but enforcement reload was not confirmed",
    )
}

fn timestamp(value: &str) -> AppResult<String> {
    if value.len() > 64 {
        return Err(malformed());
    }
    Ok(DateTime::parse_from_rfc3339(value)
        .map_err(|_| malformed())?
        .with_timezone(&Utc)
        .to_rfc3339_opts(SecondsFormat::AutoSi, true))
}

fn valid_address(value: &str) -> bool {
    let (ip, mask) = value
        .split_once('/')
        .map_or((value, None), |(ip, mask)| (ip, Some(mask)));
    let Ok(ip) = ip.parse::<IpAddr>() else {
        return false;
    };
    mask.is_none_or(|mask| {
        mask.parse::<u8>()
            .is_ok_and(|n| n <= if ip.is_ipv4() { 32 } else { 128 })
    })
}

impl BlockedIpView {
    fn from_native(value: &Value) -> AppResult<Self> {
        let field = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .ok_or_else(malformed)
        };
        let id = field("id")?;
        let address = field("address")?;
        let reason = field("reason")?;
        if !native_id(id)
            || !valid_address(address)
            || reason.is_empty()
            || reason.len() > 128
            || !reason
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(malformed());
        }
        let expires_at = match value.get("expiresAt") {
            Some(Value::Null) => None,
            Some(Value::String(s)) => Some(timestamp(s)?),
            _ => return Err(malformed()),
        };
        Ok(Self {
            id: id.into(),
            address: address.into(),
            reason: reason.into(),
            created_at: timestamp(field("createdAt")?)?,
            expires_at,
        })
    }
}

async fn get(stalwart: &Stalwart, ids: &[String]) -> AppResult<Vec<BlockedIpView>> {
    let response = stalwart
        .manage_bounded(
            "x:BlockedIp/get",
            json!({"ids":ids,"properties":PROPERTIES}),
        )
        .await?;
    let list = response
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    let missing = response
        .get("notFound")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    let mut seen = HashSet::new();
    let mut result = Vec::with_capacity(list.len());
    for item in list {
        let item = BlockedIpView::from_native(item)?;
        if !ids.contains(&item.id) || !seen.insert(item.id.clone()) {
            return Err(malformed());
        }
        result.push(item);
    }
    for id in missing {
        let id = id.as_str().ok_or_else(malformed)?;
        if !ids.iter().any(|v| v == id) || !seen.insert(id.to_owned()) {
            return Err(malformed());
        }
    }
    if seen.len() != ids.len() {
        return Err(malformed());
    }
    Ok(result)
}

pub(crate) async fn list(stalwart: &Stalwart) -> AppResult<BlockedIps> {
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let mut total = None;
    loop {
        let response = stalwart.manage_bounded("x:BlockedIp/query", json!({"filter":{}, "calculateTotal":true, "position":ids.len(), "limit":PAGE, "sort":[{"property":"id","isAscending":true}]})).await?;
        let count = response
            .get("total")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n <= MAX_ITEMS)
            .ok_or_else(malformed)?;
        if total.is_some_and(|old| old != count)
            || response.get("position").and_then(Value::as_u64) != Some(ids.len() as u64)
        {
            return Err(malformed());
        }
        total = Some(count);
        let page = response
            .get("ids")
            .and_then(Value::as_array)
            .ok_or_else(malformed)?;
        if page.len() > PAGE
            || ids.len() + page.len() > count
            || (page.is_empty() && ids.len() < count)
        {
            return Err(malformed());
        }
        for id in page {
            let id = id
                .as_str()
                .filter(|id| native_id(id))
                .ok_or_else(malformed)?;
            if !seen.insert(id.to_owned()) {
                return Err(malformed());
            }
            ids.push(id.to_owned());
        }
        if ids.len() == count {
            break;
        }
    }
    let mut items = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(PAGE) {
        let values = get(stalwart, chunk).await?;
        if values.len() != chunk.len() {
            return Err(malformed());
        }
        items.extend(values);
    }
    Ok(BlockedIps { items })
}

pub(crate) fn validate(id: &str, request: &UnblockRequest) -> AppResult<()> {
    let expected = &request.expected;
    let canonical = BlockedIpView::from_native(&json!({
        "id": expected.id, "address": expected.address, "reason": expected.reason,
        "createdAt": expected.created_at, "expiresAt": expected.expires_at,
    }));
    if !native_id(id)
        || expected.id != id
        || request.confirm_address != expected.address
        || canonical.as_ref().ok() != Some(expected)
    {
        return Err(AppError::invalid(
            "server.blocked_ip_invalid_confirmation",
            "Confirm the exact blocked IP address and record ID",
        ));
    }
    Ok(())
}

pub(crate) async fn unblock(
    stalwart: &Stalwart,
    id: &str,
    request: &UnblockRequest,
) -> AppResult<UnblockResult> {
    validate(id, request)?;
    let actual = get(stalwart, &[id.to_owned()]).await?;
    if actual.as_slice() != [request.expected.clone()] {
        return Err(stale());
    }
    let response = stalwart
        .manage_bounded("x:BlockedIp/set", json!({"destroy":[id]}))
        .await
        .map_err(|_| unknown())?;
    if response
        .get("notDestroyed")
        .and_then(Value::as_object)
        .is_some_and(|v| {
            v.len() == 1
                && v.get(id)
                    .and_then(|e| e.get("type"))
                    .and_then(Value::as_str)
                    .is_some()
        })
        && response
            .get("destroyed")
            .is_none_or(|v| v.is_null() || v.as_array().is_some_and(Vec::is_empty))
    {
        return Err(AppError::conflict(
            "stalwart.rejected",
            "Stalwart rejected the operation",
        ));
    }
    if response.get("destroyed") != Some(&json!([id]))
        || [
            "notDestroyed",
            "created",
            "updated",
            "notCreated",
            "notUpdated",
        ]
        .iter()
        .any(|key| {
            response
                .get(key)
                .is_some_and(|v| !v.is_null() && v.as_object().is_none_or(|m| !m.is_empty()))
        })
    {
        return Err(unknown());
    }
    if !get(stalwart, &[id.to_owned()])
        .await
        .map_err(|_| unknown())?
        .is_empty()
    {
        return Err(unknown());
    }
    let action = ServerActionRequest {
        action: ServerAction::ReloadBlockedIps,
        confirm: true,
    };
    let response = stalwart
        .manage_bounded("x:Action/set", action.native_arguments()?)
        .await
        .map_err(|_| reload_unknown())?;
    action
        .project_native(&response)
        .map_err(|_| reload_unknown())?;
    Ok(UnblockResult {
        id: id.to_owned(),
        unblocked: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::post};
    use std::{collections::VecDeque, sync::Arc};
    use tokio::sync::Mutex;

    fn record() -> Value {
        json!({"id":"b", "address":"192.0.2.1", "reason":"authFailure", "createdAt":"2026-01-01T00:00:00Z", "expiresAt":null})
    }

    async fn fixture(
        responses: Vec<Value>,
    ) -> (
        Stalwart,
        Arc<Mutex<Vec<String>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let responses = Arc::new(Mutex::new(VecDeque::from(responses)));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let captured = calls.clone();
        let router = Router::new().route(
            "/jmap/",
            post(move |Json(request): Json<Value>| {
                let responses = responses.clone();
                let captured = captured.clone();
                async move {
                    let method = request["methodCalls"][0][0].as_str().unwrap();
                    captured.lock().await.push(method.to_owned());
                    let response = responses.lock().await.pop_front().unwrap();
                    Json(json!({"methodResponses":[[method,response,"0"]]}))
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut settings = crate::config::test_settings().stalwart;
        settings.base_url = format!("http://{address}").parse().unwrap();
        (Stalwart::new(&settings).unwrap(), calls, task)
    }

    fn request() -> UnblockRequest {
        UnblockRequest {
            confirm_address: "192.0.2.1".into(),
            expected: BlockedIpView::from_native(&record()).unwrap(),
        }
    }

    #[test]
    fn native_fields_and_confirmation_are_validated() {
        let mut value = record();
        assert!(
            BlockedIpView::from_native(&value)
                .unwrap()
                .expires_at
                .is_none()
        );
        value["expiresAt"] = json!("2026-01-02T00:00:00Z");
        assert!(
            BlockedIpView::from_native(&value)
                .unwrap()
                .expires_at
                .is_some()
        );
        for (key, bad) in [
            ("id", json!("bad/id")),
            ("address", json!("invalid")),
            ("createdAt", json!("invalid")),
            ("expiresAt", json!(42)),
            ("reason", json!("")),
        ] {
            let mut value = record();
            value[key] = bad;
            assert!(BlockedIpView::from_native(&value).is_err());
        }
        let mut request = request();
        request.confirm_address = "192.0.2.2".into();
        assert_eq!(
            validate("b", &request).unwrap_err().code(),
            "server.blocked_ip_invalid_confirmation"
        );
        assert!(validate("bad/id", &request).is_err());
        assert!(serde_json::from_value::<UnblockRequest>(json!({"confirm_address":"192.0.2.1","expected":{"id":"b","address":"192.0.2.1","reason":"manual","created_at":"2026-01-01T00:00:00Z"}})).is_err());
    }

    #[tokio::test]
    async fn unblock_requires_readback_and_reload_without_replaying_destroy() {
        let original = json!({"list":[record()],"notFound":[]});
        let absent = json!({"list":[],"notFound":["b"]});
        let ack = json!({"destroyed":["b"]});
        let reload = json!({"created":{"operation":{"id":"b"}}});
        let (client, calls, task) =
            fixture(vec![original.clone(), ack.clone(), absent.clone(), reload]).await;
        assert!(unblock(&client, "b", &request()).await.unwrap().unblocked);
        assert_eq!(
            *calls.lock().await,
            [
                "x:BlockedIp/get",
                "x:BlockedIp/set",
                "x:BlockedIp/get",
                "x:Action/set"
            ]
        );
        task.abort();
        for (responses, code) in [
            (
                vec![json!({"list":[],"notFound":["b"]})],
                "server.blocked_ip_stale",
            ),
            (
                vec![
                    json!({"list":[{"id":"b","address":"192.0.2.1","reason":"manual","createdAt":"2026-01-01T00:00:00Z","expiresAt":null}],"notFound":[]}),
                ],
                "server.blocked_ip_stale",
            ),
            (
                vec![
                    original.clone(),
                    json!({"notDestroyed":{"b":{"type":"forbidden"}}}),
                ],
                "stalwart.rejected",
            ),
            (
                vec![original.clone(), json!({})],
                "server.blocked_ip_destroy_unknown",
            ),
            (
                vec![
                    original.clone(),
                    json!({"destroyed":["b"],"updated":{"c":null}}),
                ],
                "server.blocked_ip_destroy_unknown",
            ),
            (
                vec![original.clone(), ack.clone(), json!({})],
                "server.blocked_ip_destroy_unknown",
            ),
            (
                vec![original.clone(), ack.clone(), original.clone()],
                "server.blocked_ip_destroy_unknown",
            ),
            (
                vec![original.clone(), ack.clone(), absent.clone(), json!({})],
                "server.blocked_ip_reload_unknown",
            ),
        ] {
            let (client, calls, task) = fixture(responses).await;
            assert_eq!(
                unblock(&client, "b", &request()).await.unwrap_err().code(),
                code
            );
            assert!(
                calls
                    .lock()
                    .await
                    .iter()
                    .filter(|method| *method == "x:BlockedIp/set")
                    .count()
                    <= 1
            );
            task.abort();
        }
    }

    #[tokio::test]
    async fn listing_rejects_incomplete_or_malformed_native_pages() {
        let (client, _, task) = fixture(vec![
            json!({"position":0,"total":1,"ids":["b"]}),
            json!({"list":[record()],"notFound":[]}),
        ])
        .await;
        assert_eq!(list(&client).await.unwrap().items.len(), 1);
        task.abort();
        for response in [
            json!({}),
            json!({"position":0,"total":1,"ids":[]}),
            json!({"position":0,"total":10001,"ids":[]}),
            json!({"position":0,"total":1,"ids":["bad/id"]}),
        ] {
            let (client, _, task) = fixture(vec![response]).await;
            assert!(list(&client).await.is_err());
            task.abort();
        }
    }

    #[tokio::test]
    async fn listing_handles_multiple_pages_and_rejects_drift_or_missing_records() {
        let mut second = record();
        second["id"] = json!("c");
        second["address"] = json!("192.0.2.2");
        let first = json!({"position":0,"total":2,"ids":["b"]});
        let last = json!({"position":1,"total":2,"ids":["c"]});
        let (client, calls, task) = fixture(vec![
            first.clone(),
            last.clone(),
            json!({"list":[record(),second],"notFound":[]}),
        ])
        .await;
        assert_eq!(list(&client).await.unwrap().items.len(), 2);
        assert_eq!(
            *calls.lock().await,
            ["x:BlockedIp/query", "x:BlockedIp/query", "x:BlockedIp/get"]
        );
        task.abort();
        for responses in [
            vec![first.clone(), json!({"position":1,"total":2,"ids":["b"]})],
            vec![first.clone(), json!({"position":1,"total":1,"ids":[]})],
            vec![first, last, json!({"list":[record()],"notFound":["c"]})],
        ] {
            let (client, _, task) = fixture(responses).await;
            assert!(list(&client).await.is_err());
            task.abort();
        }
        let (client, calls, task) = fixture(vec![json!({"position":0,"total":0,"ids":[]})]).await;
        assert_eq!(list(&client).await.unwrap().items.len(), 0);
        assert_eq!(*calls.lock().await, ["x:BlockedIp/query"]);
        task.abort();
    }
}
