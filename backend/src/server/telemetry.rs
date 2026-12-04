//! Native telemetry configuration: tracer sources, their event level and whether the
//! Prometheus endpoint is registered. The registry readback is distinct from the panel's
//! live Prometheus scrape.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::ToSchema;

use crate::{
    error::{AppError, AppResult},
    metrics::SourceState,
    server::operations::{LogLevel, native_id},
    stalwart::Stalwart,
};

pub(crate) const TRACER_OBJECT: &str = "Tracer";
const METRICS_OBJECT: &str = "Metrics";
const EVENT_LEVEL_OBJECT: &str = "EventTracingLevel";
/// The native object is one row per override; refuse an implausible page rather than
/// returning an unbounded settings response.
const MAX_EVENT_LEVELS: usize = 1_000;

/// Only fields that describe the source and its level. Event lists, paths, headers,
/// authentication values and collector URLs stay out of the projection.
pub(crate) const TRACER_PROPERTIES: &[&str] =
    &["@type", "enable", "level", "eventsPolicy", "lossy"];

const METRICS_PROPERTIES: &[&str] = &["prometheus", "serviceName", "metricsPolicy"];
const EVENT_LEVEL_PROPERTIES: &[&str] = &["event", "level"];

fn invalid_patch() -> AppError {
    AppError::invalid(
        "server.invalid_telemetry",
        "Invalid telemetry settings patch",
    )
}

fn valid_event(event: &str) -> AppResult<()> {
    if event.len() > 50 || super::operations::native_event_category(event).is_none() {
        return Err(AppError::invalid(
            "server.invalid_telemetry",
            "Event identifier is not a native event name",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TracerKind {
    Log,
    Stdout,
    Journal,
    OtelHttp,
    OtelGrpc,
}

impl TracerKind {
    fn from_native(value: &Value) -> AppResult<Self> {
        match value.as_str() {
            Some("Log") => Ok(Self::Log),
            Some("Stdout") => Ok(Self::Stdout),
            Some("Journal") => Ok(Self::Journal),
            Some("OtelHttp") => Ok(Self::OtelHttp),
            Some("OtelGrpc") => Ok(Self::OtelGrpc),
            _ => Err(AppError::upstream("native tracer type is not supported")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum EventPolicy {
    Include,
    Exclude,
}

impl EventPolicy {
    fn from_native(value: &Value) -> AppResult<Self> {
        match value.as_str() {
            Some("include") => Ok(Self::Include),
            Some("exclude") => Ok(Self::Exclude),
            _ => Err(AppError::upstream("native event policy is not supported")),
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TracerView {
    pub(crate) id: String,
    pub(crate) kind: TracerKind,
    pub(crate) enabled: bool,
    pub(crate) level: LogLevel,
    pub(crate) events_policy: EventPolicy,
    pub(crate) lossy: bool,
}

impl TracerView {
    fn from_native(value: &Value) -> AppResult<Self> {
        let invalid = || AppError::upstream("native tracer projection invalid");
        let id = value["id"]
            .as_str()
            .filter(|id| native_id(id))
            .ok_or_else(invalid)?
            .to_owned();
        let kind = TracerKind::from_native(&value["@type"])?;
        let enabled = value["enable"].as_bool().ok_or_else(invalid)?;
        let level = serde_json::from_value(value["level"].clone()).map_err(|_| invalid())?;
        let events_policy = EventPolicy::from_native(&value["eventsPolicy"])?;
        let lossy = value["lossy"].as_bool().ok_or_else(invalid)?;
        Ok(Self {
            id,
            kind,
            enabled,
            level,
            events_policy,
            lossy,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum EventLevel {
    Disable,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EventTracingView {
    pub(crate) id: String,
    pub(crate) event: String,
    pub(crate) level: EventLevel,
}

impl EventTracingView {
    fn from_native(value: &Value) -> AppResult<Self> {
        let invalid = || AppError::upstream("native event tracing projection invalid");
        let id = value["id"]
            .as_str()
            .filter(|id| native_id(id))
            .ok_or_else(invalid)?
            .to_owned();
        let event = value["event"].as_str().ok_or_else(invalid)?;
        valid_event(event)?;
        let level = serde_json::from_value(value["level"].clone()).map_err(|_| invalid())?;
        Ok(Self {
            id,
            event: event.to_owned(),
            level,
        })
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EventTracingCreate {
    pub(crate) event: String,
    pub(crate) level: EventLevel,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EventTracingPatch {
    pub(crate) level: EventLevel,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrometheusView {
    pub(crate) enabled: bool,
    /// A secret or username is configured. The values themselves are never returned.
    pub(crate) authentication_configured: bool,
    pub(crate) service_name: String,
    pub(crate) metrics_policy: EventPolicy,
    /// The panel's last scrape, not the stored registry value.
    pub(crate) observed: SourceState,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TelemetryView {
    pub(crate) tracers: Vec<TracerView>,
    pub(crate) prometheus: PrometheusView,
    pub(crate) event_levels: Vec<EventTracingView>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[expect(
    clippy::option_option,
    reason = "An omitted field, explicit null and a concrete value are distinct wire states."
)]
pub(crate) struct TracerPatch {
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) enable: Option<Option<bool>>,
    #[serde(
        default,
        deserialize_with = "super::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) level: Option<Option<LogLevel>>,
}

impl TracerPatch {
    /// Omitted fields stay unchanged. An explicit null is not a supported edit.
    pub(crate) fn changes(&self) -> AppResult<Value> {
        let mut changes = Map::new();
        if let Some(enable) = &self.enable {
            let Some(enable) = enable else {
                return Err(invalid_patch());
            };
            changes.insert("enable".into(), Value::Bool(*enable));
        }
        if let Some(level) = &self.level {
            let Some(level) = level else {
                return Err(invalid_patch());
            };
            changes.insert(
                "level".into(),
                serde_json::to_value(level).map_err(AppError::internal)?,
            );
        }
        if changes.is_empty() {
            return Err(invalid_patch());
        }
        Ok(Value::Object(changes))
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TelemetrySaveResult {
    pub(crate) activation: super::Activation,
    pub(crate) telemetry: TelemetryView,
}

struct PrometheusConfig {
    enabled: bool,
    authentication_configured: bool,
    service_name: String,
    metrics_policy: EventPolicy,
}

impl PrometheusConfig {
    fn from_native(value: &Value) -> AppResult<Self> {
        let invalid = || AppError::upstream("native metrics projection invalid");
        let prometheus = value["prometheus"].as_object().ok_or_else(invalid)?;
        let enabled = match prometheus.get("@type").and_then(Value::as_str) {
            Some("Enabled") => true,
            Some("Disabled") => false,
            _ => return Err(invalid()),
        };
        let auth_secret = prometheus.get("authSecret").is_some_and(|secret| {
            !secret.is_null()
                && secret
                    .get("@type")
                    .and_then(Value::as_str)
                    .is_none_or(|kind| kind != "None")
        });
        let auth_username = prometheus
            .get("authUsername")
            .and_then(Value::as_str)
            .is_some_and(|name| !name.is_empty());
        let service_name = value["serviceName"]
            .as_str()
            .filter(|name| !name.is_empty() && name.len() <= 256)
            .ok_or_else(invalid)?
            .to_owned();
        let metrics_policy = EventPolicy::from_native(&value["metricsPolicy"])?;
        Ok(Self {
            enabled,
            authentication_configured: auth_secret || auth_username,
            service_name,
            metrics_policy,
        })
    }

    fn view(&self, observed: SourceState) -> PrometheusView {
        PrometheusView {
            enabled: self.enabled,
            authentication_configured: self.authentication_configured,
            service_name: self.service_name.clone(),
            metrics_policy: self.metrics_policy,
            observed,
        }
    }

    async fn read(stalwart: &Stalwart) -> AppResult<Self> {
        let value = stalwart
            .manage_singleton(METRICS_OBJECT, METRICS_PROPERTIES)
            .await?
            .ok_or_else(|| AppError::upstream("native metrics singleton unavailable"))?;
        Self::from_native(&value)
    }
}

async fn read_one(
    stalwart: &Stalwart,
    object: &str,
    id: &str,
    properties: &[&str],
) -> AppResult<Option<Value>> {
    let result = stalwart
        .manage(
            &format!("x:{object}/get"),
            serde_json::json!({"ids": [id], "properties": properties}),
        )
        .await?;
    let list = result["list"]
        .as_array()
        .ok_or_else(|| AppError::upstream("native object response has no list"))?;
    match list.as_slice() {
        [value] if value["id"].as_str() == Some(id) => Ok(Some(value.clone())),
        [] if result["notFound"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|value| value.as_str() == Some(id))) =>
        {
            Ok(None)
        }
        _ => Err(AppError::upstream("unexpected native object response")),
    }
}

pub(crate) async fn read(stalwart: &Stalwart, observed: SourceState) -> AppResult<TelemetryView> {
    let tracers = crate::directory::load_all(stalwart, TRACER_OBJECT, TRACER_PROPERTIES)
        .await?
        .iter()
        .map(TracerView::from_native)
        .collect::<AppResult<Vec<_>>>()?;
    let event_levels = load_event_levels(stalwart).await?;
    let prometheus = PrometheusConfig::read(stalwart).await?.view(observed);
    Ok(TelemetryView {
        tracers,
        prometheus,
        event_levels,
    })
}

async fn load_event_levels(stalwart: &Stalwart) -> AppResult<Vec<EventTracingView>> {
    let values =
        crate::directory::load_all(stalwart, EVENT_LEVEL_OBJECT, EVENT_LEVEL_PROPERTIES).await?;
    if values.len() > MAX_EVENT_LEVELS {
        return Err(AppError::upstream(
            "native event tracing count exceeds the bounded page",
        ));
    }
    let mut levels = values
        .iter()
        .map(EventTracingView::from_native)
        .collect::<AppResult<Vec<_>>>()?;
    levels.sort_by(|left, right| left.event.cmp(&right.event));
    Ok(levels)
}

async fn read_event_level(stalwart: &Stalwart, id: &str) -> AppResult<Option<Value>> {
    read_one(stalwart, EVENT_LEVEL_OBJECT, id, EVENT_LEVEL_PROPERTIES).await
}

/// Create one event-level override. The event identifier is immutable in native storage;
/// the call accepts only the event name and level, then verifies both by readback.
pub(crate) async fn create_event_level(
    stalwart: &Stalwart,
    request: &EventTracingCreate,
) -> AppResult<EventTracingView> {
    let event = request.event.trim();
    valid_event(event)?;
    let create = serde_json::json!({"event": event, "level": request.level});
    let result = stalwart
        .manage_set(
            EVENT_LEVEL_OBJECT,
            serde_json::json!({"create": {"event-level": create}}),
        )
        .await
        .map_err(|error| match error {
            AppError::Upstream(_) => super::save_unknown(),
            AppError::Conflict {
                code: "address.taken",
                ..
            } => AppError::conflict(
                "server.event_level_exists",
                "This event already has a tracing override",
            ),
            error => error,
        })?;
    let id = result["created"]["event-level"]["id"]
        .as_str()
        .filter(|id| native_id(id))
        .ok_or_else(super::save_unknown)?;
    let actual = read_event_level(stalwart, id)
        .await
        .map_err(|_| super::save_unknown())?
        .ok_or_else(super::save_unknown)?;
    let view = EventTracingView::from_native(&actual).map_err(|_| super::save_unknown())?;
    if view.event != event || view.level != request.level {
        return Err(super::save_unknown());
    }
    Ok(view)
}

/// Update only the level of an existing event override.
pub(crate) async fn update_event_level(
    stalwart: &Stalwart,
    id: &str,
    level: EventLevel,
) -> AppResult<EventTracingView> {
    if !native_id(id) {
        return Err(AppError::NotFound("event level"));
    }
    read_event_level(stalwart, id)
        .await?
        .ok_or(AppError::NotFound("event level"))?;
    stalwart
        .manage_set(
            EVENT_LEVEL_OBJECT,
            serde_json::json!({"update": {id: {"level": level}}}),
        )
        .await
        .map_err(|error| match error {
            AppError::Upstream(_) => super::save_unknown(),
            error => error,
        })?;
    let actual = read_event_level(stalwart, id)
        .await
        .map_err(|_| super::save_unknown())?
        .ok_or_else(super::save_unknown)?;
    let view = EventTracingView::from_native(&actual).map_err(|_| super::save_unknown())?;
    if view.level != level {
        return Err(super::save_unknown());
    }
    Ok(view)
}

/// Remove one event override and verify it no longer exists.
pub(crate) async fn delete_event_level(stalwart: &Stalwart, id: &str) -> AppResult<()> {
    if !native_id(id) {
        return Err(AppError::NotFound("event level"));
    }
    read_event_level(stalwart, id)
        .await?
        .ok_or(AppError::NotFound("event level"))?;
    stalwart
        .manage_set(EVENT_LEVEL_OBJECT, serde_json::json!({"destroy": [id]}))
        .await
        .map_err(|error| match error {
            AppError::Upstream(_) => super::save_unknown(),
            error => error,
        })?;
    if read_event_level(stalwart, id)
        .await
        .map_err(|_| super::save_unknown())?
        .is_some()
    {
        return Err(super::save_unknown());
    }
    Ok(())
}

/// Update only an existing tracer's enable flag and level. The requested values must be
/// present in a fresh readback; no other native property is submitted.
pub(crate) async fn update_tracer(
    stalwart: &Stalwart,
    id: &str,
    changes: Value,
) -> AppResult<TracerView> {
    if !native_id(id) {
        return Err(AppError::NotFound("tracer"));
    }
    let requested = changes.as_object().ok_or_else(invalid_patch)?.clone();
    if requested.is_empty() {
        return Err(invalid_patch());
    }
    read_one(stalwart, TRACER_OBJECT, id, TRACER_PROPERTIES)
        .await?
        .ok_or(AppError::NotFound("tracer"))?;
    stalwart
        .manage_set(TRACER_OBJECT, serde_json::json!({"update": {id: changes}}))
        .await
        .map_err(|error| match error {
            AppError::Upstream(_) => super::save_unknown(),
            error => error,
        })?;
    let actual = read_one(stalwart, TRACER_OBJECT, id, TRACER_PROPERTIES)
        .await
        .map_err(|_| super::save_unknown())?
        .ok_or_else(super::save_unknown)?;
    if requested
        .iter()
        .any(|(key, value)| actual.get(key) != Some(value))
    {
        return Err(super::save_unknown());
    }
    TracerView::from_native(&actual).map_err(|_| super::save_unknown())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tracer_projection_keeps_only_source_and_level_fields() {
        let tracer = TracerView::from_native(&json!({
            "id": "b",
            "@type": "Log",
            "enable": true,
            "level": "debug",
            "eventsPolicy": "exclude",
            "lossy": false,
            "path": "/var/log/PRIVATE_PATH",
            "httpHeaders": {"authorization": "PRIVATE_HEADER"}
        }))
        .unwrap();
        let wire = serde_json::to_string(&tracer).unwrap();
        assert!(!wire.contains("PRIVATE_PATH"));
        assert!(!wire.contains("PRIVATE_HEADER"));
        assert_eq!(tracer.level, LogLevel::Debug);
        assert!(
            TracerView::from_native(&json!({
                "id": "b", "@type": "Webhook", "enable": true, "level": "info",
                "eventsPolicy": "exclude", "lossy": false
            }))
            .is_err()
        );
    }

    #[test]
    fn event_level_projection_uses_native_values_and_rejects_bad_events() {
        let view = EventTracingView::from_native(&json!({
            "id": "b", "event": "auth.failed", "level": "disable"
        }))
        .unwrap();
        assert_eq!(view.level, EventLevel::Disable);
        assert!(valid_event("auth.failed").is_ok());
        for event in [
            "auth failure",
            "Auth.Failed",
            "auth.failed.extra",
            "",
            "a.-b",
            "auth-failed.auth-failed.auth-failed.auth-failed.auth-failed",
        ] {
            assert!(
                valid_event(event).is_err(),
                "{event} must not be accepted as a native event"
            );
        }
        assert!(
            EventTracingView::from_native(&json!({
                "id": "b", "event": "auth.failed", "level": "off"
            }))
            .is_err()
        );
    }

    #[test]
    fn prometheus_projection_hides_credentials() {
        let config = PrometheusConfig::from_native(&json!({
            "serviceName": "stalwart",
            "metricsPolicy": "exclude",
            "prometheus": {
                "@type": "Enabled",
                "authSecret": {"@type": "Value", "value": "PRIVATE_SECRET"},
                "authUsername": "PRIVATE_USER"
            }
        }))
        .unwrap();
        let view = config.view(SourceState::AuthFailed);
        let wire = serde_json::to_string(&view).unwrap();
        assert!(!wire.contains("PRIVATE_SECRET"));
        assert!(!wire.contains("PRIVATE_USER"));
        assert!(view.authentication_configured);
    }

    #[test]
    fn prometheus_projection_distinguishes_no_secret() {
        let disabled = PrometheusConfig::from_native(&json!({
            "serviceName": "stalwart",
            "metricsPolicy": "exclude",
            "prometheus": {"@type": "Disabled"}
        }))
        .unwrap();
        assert!(!disabled.authentication_configured);
        assert!(!disabled.enabled);
        let enabled = PrometheusConfig::from_native(&json!({
            "serviceName": "stalwart",
            "metricsPolicy": "include",
            "prometheus": {
                "@type": "Enabled",
                "authSecret": {"@type": "None"},
                "authUsername": null
            }
        }))
        .unwrap();
        assert!(!enabled.authentication_configured);
        assert!(enabled.enabled);
    }

    #[test]
    fn tracer_patch_rejects_empty_null_and_unknown_fields() {
        let patch: TracerPatch =
            serde_json::from_value(json!({"enable": false, "level": "trace"})).unwrap();
        assert_eq!(
            patch.changes().unwrap(),
            json!({"enable": false, "level": "trace"})
        );
        for body in [
            json!({}),
            json!({"enable": null}),
            json!({"level": null}),
            json!({"events": ["delivery.sent"]}),
        ] {
            let Ok(patch) = serde_json::from_value::<TracerPatch>(body) else {
                continue;
            };
            assert!(patch.changes().is_err());
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The fixture models the native registry responses needed by the projection tests."
    )]
    async fn fixture() -> (Stalwart, std::sync::Arc<tokio::sync::Mutex<Value>>) {
        use axum::{Json, Router, routing::post};
        use serde_json::Value;
        use std::sync::Arc;

        let stored = Arc::new(tokio::sync::Mutex::new(json!({
            "Tracer": {
                "b": {
                    "id": "b", "@type": "Log", "enable": true, "level": "info",
                    "eventsPolicy": "exclude", "lossy": false,
                    "path": "/var/log/PRIVATE_PATH"
                }
            },
            "Metrics": {"singleton": {
                "id": "singleton", "serviceName": "stalwart",
                "metricsPolicy": "exclude",
                "metrics": {"private": "PRIVATE_METRICS"},
                "prometheus": {"@type": "Disabled"}
            }},
            "EventTracingLevel": {}
        })));
        let native = stored.clone();
        let router = Router::new().route(
            "/jmap/",
            post(move |Json(request): Json<Value>| {
                let native = native.clone();
                async move {
                    let call = &request["methodCalls"][0];
                    let method = call[0].as_str().unwrap();
                    let object = method
                        .strip_prefix("x:")
                        .unwrap()
                        .split('/')
                        .next()
                        .unwrap();
                    let mut values = native.lock().await;
                    let result = if method.ends_with("/query") {
                        let ids: Vec<_> = values[object]
                            .as_object()
                            .unwrap()
                            .keys()
                            .cloned()
                            .collect();
                        json!({"ids": ids, "total": ids.len()})
                    } else if method.ends_with("/set") {
                        let mut response = json!({});
                        if object == "Metrics" {
                            let update = call[1]["update"]["singleton"].as_object().unwrap();
                            values[object]["singleton"]
                                .as_object_mut()
                                .unwrap()
                                .extend(update.clone());
                            response["updated"] = json!({"singleton": null});
                        } else {
                            if let Some(create) = call[1]["create"].as_object() {
                                let (name, value) = create.iter().next().unwrap();
                                let duplicate = values[object]
                                    .as_object()
                                    .unwrap()
                                    .values()
                                    .any(|stored| stored["event"] == value["event"]);
                                if duplicate {
                                    response["notCreated"] = json!({
                                        name: {"type": "primaryKeyViolation"}
                                    });
                                } else {
                                    let id = "c";
                                    let mut value = value.clone();
                                    value["id"] = json!(id);
                                    values[object][id] = value;
                                    response["created"] = json!({name: {"id": id}});
                                }
                            }
                            if let Some(update) = call[1]["update"].as_object() {
                                for (id, changes) in update {
                                    values[object][id]
                                        .as_object_mut()
                                        .unwrap()
                                        .extend(changes.as_object().unwrap().clone());
                                }
                                response["updated"] = json!({update.keys().next().unwrap(): null});
                            }
                            if let Some(destroy) = call[1]["destroy"].as_array() {
                                for id in destroy {
                                    values[object]
                                        .as_object_mut()
                                        .unwrap()
                                        .remove(id.as_str().unwrap());
                                }
                                response["destroyed"] = json!(destroy);
                            }
                        }
                        response
                    } else {
                        let ids = call[1]["ids"].as_array().unwrap();
                        let mut list = Vec::new();
                        let mut not_found = Vec::new();
                        for id in ids {
                            match id.as_str().and_then(|id| values[object].get(id)) {
                                Some(value) => list.push(value.clone()),
                                None => not_found.push(id.clone()),
                            }
                        }
                        json!({"list": list, "notFound": not_found})
                    };
                    Json(json!({"methodResponses": [[method, result, "0"]]}))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let settings = crate::config::StalwartSettings {
            base_url: format!("http://{address}").parse().unwrap(),
            connect_to: None,
            username: "admin".into(),
            password_file: "/dev/null".into(),
            metrics: crate::config::MetricsSettings::default(),
        };
        (Stalwart::new(&settings).unwrap(), stored)
    }

    #[tokio::test]
    async fn readback_and_tracer_update_against_the_native_contract() {
        let (client, stored) = fixture().await;
        let view = read(&client, SourceState::Disabled).await.unwrap();
        assert_eq!(view.tracers.len(), 1);
        assert_eq!(view.tracers[0].id, "b");
        assert!(!view.prometheus.enabled);
        let wire = serde_json::to_string(&view).unwrap();
        assert!(!wire.contains("PRIVATE_PATH"));
        assert!(!wire.contains("PRIVATE_METRICS"));

        let updated = update_tracer(&client, "b", json!({"level": "trace", "enable": false}))
            .await
            .unwrap();
        assert_eq!(updated.level, LogLevel::Trace);
        assert!(!updated.enabled);
        assert_eq!(stored.lock().await["Tracer"]["b"]["level"], "trace");

        let created = create_event_level(
            &client,
            &EventTracingCreate {
                event: "auth.failed".into(),
                level: EventLevel::Disable,
            },
        )
        .await
        .unwrap();
        assert_eq!(created.event, "auth.failed");
        assert_eq!(created.level, EventLevel::Disable);
        let duplicate = create_event_level(
            &client,
            &EventTracingCreate {
                event: "auth.failed".into(),
                level: EventLevel::Info,
            },
        )
        .await
        .unwrap_err();
        match duplicate {
            AppError::Conflict { code, .. } => {
                assert_eq!(code, "server.event_level_exists");
            }
            other => panic!("unexpected duplicate error: {other:?}"),
        }
        let updated = update_event_level(&client, &created.id, EventLevel::Trace)
            .await
            .unwrap();
        assert_eq!(updated.level, EventLevel::Trace);
        delete_event_level(&client, &created.id).await.unwrap();
        assert!(
            read(&client, SourceState::Disabled)
                .await
                .unwrap()
                .event_levels
                .is_empty()
        );

        {
            let mut values = stored.lock().await;
            values["Metrics"]["singleton"]["prometheus"] = json!({
                "@type": "Enabled",
                "authSecret": {"@type": "Value", "value": "PRIVATE_SECRET"},
                "authUsername": "PRIVATE_USER"
            });
        }
        let view = read(&client, SourceState::AuthFailed).await.unwrap();
        assert!(view.prometheus.enabled);
        assert!(view.prometheus.authentication_configured);
        assert!(
            !serde_json::to_string(&view)
                .unwrap()
                .contains("PRIVATE_SECRET")
        );
    }
}
