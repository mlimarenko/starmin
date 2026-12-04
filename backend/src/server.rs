//! Bounded native server settings. Durations and rate periods are milliseconds.
//! Patches address one singleton and never replace unexposed native properties.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use utoipa::ToSchema;

use crate::error::{AppError, AppResult};

pub(crate) mod blocked_ips;
pub(crate) mod cluster;
mod log_details;
pub(crate) mod operations;
pub(crate) mod smtp;
pub(crate) mod telemetry;
pub(crate) mod tls;
use smtp::{
    SmtpDataChanges, SmtpDataSettings, SmtpRcptChanges, SmtpRcptSettings, SmtpSessionChanges,
    SmtpSessionSettings, SystemChanges, SystemSettings,
};

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[expect(
    clippy::option_option,
    reason = "Patch wire values distinguish omitted, explicit null and an explicit value."
)]
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rate {
    pub(crate) count: u64,
    /// Milliseconds, not seconds.
    pub(crate) period: u64,
}

fn invalid() -> AppError {
    AppError::invalid("server.invalid_settings", "Invalid server settings patch")
}

trait Bounded {
    fn bounded(&self, minimum: u64) -> bool;
}

impl Bounded for u64 {
    fn bounded(&self, minimum: u64) -> bool {
        (minimum..=MAX_SAFE_INTEGER).contains(self)
    }
}

impl Bounded for Rate {
    fn bounded(&self, _: u64) -> bool {
        (1..=1_000_000).contains(&self.count) && self.period.bounded(1)
    }
}

macro_rules! settings {
    ($name:ident { $($field:ident : $type:ty => ($wire:literal, $nullable:literal, $minimum:literal)),+ $(,)? }) => {
        #[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
        #[serde(deny_unknown_fields)]
        pub(crate) struct $name {
            $(#[serde(rename = $wire, default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
            #[schema(rename = $wire)]
            pub(crate) $field: Option<Option<$type>>,)+
        }

        impl $name {
            pub(crate) const PROPERTIES: &'static [&'static str] = &[$($wire),+];

            fn patch(&self) -> AppResult<Value> {
                let mut patch = Map::new();
                $(if let Some(value) = &self.$field {
                    match value {
                        Some(value) if value.bounded($minimum) => {},
                        None if $nullable => {},
                        _ => return Err(invalid()),
                    }
                    patch.insert($wire.into(), serde_json::to_value(value).map_err(AppError::internal)?);
                })+
                if patch.is_empty() { return Err(invalid()); }
                Ok(Value::Object(patch))
            }

            fn from_native(value: &Value) -> AppResult<Self> {
                let mut projected = Map::new();
                $(let field = value.get($wire).ok_or_else(|| AppError::upstream("native settings field missing"))?;
                if field.is_null() && !$nullable {
                    return Err(AppError::upstream("native settings field invalid"));
                }
                projected.insert($wire.into(), field.clone());)+
                let settings: Self = serde_json::from_value(Value::Object(projected))
                    .map_err(|_| AppError::upstream("native settings response invalid"))?;
                $(if settings.$field.as_ref().and_then(Option::as_ref).is_some_and(|value| !value.bounded($minimum)) {
                    return Err(AppError::upstream("native settings value outside safe bounds"));
                })+
                Ok(settings)
            }
        }
    };
}

settings!(JmapSettings {
    request_size: u64 => ("maxRequestSize", false, 1),
    concurrent_requests: u64 => ("maxConcurrentRequests", true, 1),
    upload_size: u64 => ("maxUploadSize", false, 1),
    concurrent_uploads: u64 => ("maxConcurrentUploads", true, 1),
    // Directory pagination uses batches of eight method calls.
    method_calls: u64 => ("maxMethodCalls", false, 8),
});

settings!(ImapSettings {
    max_concurrent: u64 => ("maxConcurrentConnections", true, 1),
    max_request_rate: Rate => ("rateLimit", true, 1),
    max_request_size: u64 => ("maxRequestSize", false, 1),
    timeout_anonymous: u64 => ("anonymousTimeout", false, 1),
    timeout_authenticated: u64 => ("authenticatedTimeout", false, 1),
    timeout_idle: u64 => ("idleTimeout", false, 1),
});

settings!(HttpSettings {
    rate_limit_authenticated: Rate => ("rateLimitAuthenticated", true, 1),
    rate_limit_anonymous: Rate => ("rateLimitAnonymous", true, 1),
});

settings!(RetentionSettings {
    expunge_trash_after: u64 => ("expungeTrashAfter", true, 1),
    expunge_submissions_after: u64 => ("expungeSubmissionsAfter", true, 1),
    expunge_share_notify_after: u64 => ("expungeShareNotifyAfter", true, 1),
    expunge_scheduling_inbox_after: u64 => ("expungeSchedulingInboxAfter", true, 1),
    archive_deleted_emails_for: u64 => ("archiveDeletedEmailsFor", true, 1),
    archive_deleted_accounts_for: u64 => ("archiveDeletedAccountsFor", true, 1),
    hold_mta_reports_for: u64 => ("holdMtaReportsFor", true, 1),
    hold_traces_for: u64 => ("holdTracesFor", true, 1),
    hold_metrics_for: u64 => ("holdMetricsFor", true, 1),
    max_changes_history: u64 => ("maxChangesHistory", true, 1),
});

/// Exactly one native object per request; omitted properties remain untouched.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(
    tag = "section",
    content = "changes",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub(crate) enum SettingsPatch {
    Jmap(JmapSettings),
    Imap(ImapSettings),
    Http(HttpSettings),
    Retention(RetentionSettings),
    SmtpSession(SmtpSessionChanges),
    SmtpData(SmtpDataChanges),
    SmtpRcpt(SmtpRcptChanges),
    System(SystemChanges),
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(tag = "section", content = "changes", rename_all = "kebab-case")]
pub(crate) enum SettingsSection {
    Jmap(JmapSettings),
    Imap(ImapSettings),
    Http(HttpSettings),
    Retention(RetentionSettings),
    SmtpSession(SmtpSessionSettings),
    SmtpData(SmtpDataSettings),
    SmtpRcpt(SmtpRcptSettings),
    System(SystemSettings),
}

impl SettingsPatch {
    pub(crate) fn object(&self) -> &'static str {
        match self {
            Self::Jmap(_) => "Jmap",
            Self::Imap(_) => "Imap",
            Self::Http(_) => "Http",
            Self::Retention(_) => "DataRetention",
            Self::SmtpSession(_) => "MtaInboundSession",
            Self::SmtpData(_) => "MtaStageData",
            Self::SmtpRcpt(_) => "MtaStageRcpt",
            Self::System(_) => "SystemSettings",
        }
    }

    pub(crate) fn properties(&self) -> &'static [&'static str] {
        match self {
            Self::Jmap(_) => JmapSettings::PROPERTIES,
            Self::Imap(_) => ImapSettings::PROPERTIES,
            Self::Http(_) => HttpSettings::PROPERTIES,
            Self::Retention(_) => RetentionSettings::PROPERTIES,
            Self::SmtpSession(_) => SmtpSessionSettings::PROPERTIES,
            Self::SmtpData(_) => SmtpDataSettings::PROPERTIES,
            Self::SmtpRcpt(_) => SmtpRcptSettings::PROPERTIES,
            Self::System(_) => SystemSettings::PROPERTIES,
        }
    }

    pub(crate) fn patch(&self) -> AppResult<Value> {
        match self {
            Self::Jmap(value) => value.patch(),
            Self::Imap(value) => value.patch(),
            Self::Http(value) => value.patch(),
            Self::Retention(value) => value.patch(),
            _ => Err(invalid()),
        }
    }

    pub(crate) fn native_patch(&self, native: &Value) -> AppResult<Value> {
        match self {
            Self::SmtpSession(value) => value.patch(native),
            Self::SmtpData(value) => value.patch(native),
            Self::SmtpRcpt(value) => value.patch(native),
            Self::System(value) => value.patch(native),
            _ => self.patch(),
        }
    }

    pub(crate) fn readback(&self, native: &Value) -> AppResult<SettingsSection> {
        Ok(match self {
            Self::Jmap(_) => SettingsSection::Jmap(JmapSettings::from_native(native)?),
            Self::Imap(_) => SettingsSection::Imap(ImapSettings::from_native(native)?),
            Self::Http(_) => SettingsSection::Http(HttpSettings::from_native(native)?),
            Self::Retention(_) => {
                SettingsSection::Retention(RetentionSettings::from_native(native)?)
            }
            Self::SmtpSession(_) => {
                SettingsSection::SmtpSession(SmtpSessionSettings::from_native(native)?)
            }
            Self::SmtpData(_) => SettingsSection::SmtpData(SmtpDataSettings::from_native(native)?),
            Self::SmtpRcpt(_) => SettingsSection::SmtpRcpt(SmtpRcptSettings::from_native(native)?),
            Self::System(_) => SettingsSection::System(SystemSettings::from_native(native)?),
        })
    }

    pub(crate) fn sections() -> [Self; 8] {
        [
            Self::Jmap(JmapSettings::default()),
            Self::Imap(ImapSettings::default()),
            Self::Http(HttpSettings::default()),
            Self::Retention(RetentionSettings::default()),
            Self::SmtpSession(SmtpSessionChanges::default()),
            Self::SmtpData(SmtpDataChanges::default()),
            Self::SmtpRcpt(SmtpRcptChanges::default()),
            Self::System(SystemChanges::default()),
        ]
    }
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Activation {
    /// The registry read does not expose whether its values have been activated.
    Unknown,
    /// Save acknowledged and read back; explicit reload is still needed.
    PendingReload,
    /// Runtime application is unverified; a restart may be required.
    PendingRestart,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct SettingsView {
    pub(crate) settings: Vec<SettingsSection>,
    pub(crate) activation: Activation,
    /// Registry configuration, not an observation of running sockets.
    pub(crate) listeners: Vec<ListenerView>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ListenerProtocol {
    Smtp,
    Lmtp,
    Http,
    Imap,
    Pop3,
    ManageSieve,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ListenerView {
    pub(crate) protocol: ListenerProtocol,
    pub(crate) bindings: Vec<String>,
    pub(crate) use_tls: bool,
    pub(crate) implicit_tls: bool,
    pub(crate) max_connections: Option<u64>,
}

impl ListenerView {
    pub(crate) const PROPERTIES: &'static [&'static str] = &[
        "protocol",
        "bind",
        "useTls",
        "implicitTls",
        "maxConnections",
    ];

    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        let invalid = || AppError::upstream("native listener projection invalid");
        let protocol = serde_json::from_value(value["protocol"].clone()).map_err(|_| invalid())?;
        let bind = value["bind"]
            .as_object()
            .filter(|bindings| bindings.len() <= 100)
            .ok_or_else(invalid)?;
        let mut bindings = Vec::new();
        for (address, enabled) in bind {
            if enabled != &Value::Bool(true) {
                return Err(invalid());
            }
            let address: std::net::SocketAddr = address.parse().map_err(|_| invalid())?;
            bindings.push(address.to_string());
        }
        let max_connections: Option<u64> =
            serde_json::from_value(value.get("maxConnections").ok_or_else(invalid)?.clone())
                .map_err(|_| invalid())?;
        if max_connections.is_some_and(|count| !count.bounded(1)) {
            return Err(invalid());
        }
        Ok(Self {
            protocol,
            bindings,
            use_tls: value["useTls"].as_bool().ok_or_else(invalid)?,
            implicit_tls: value["implicitTls"].as_bool().ok_or_else(invalid)?,
            max_connections,
        })
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct SaveResult {
    pub(crate) saved: bool,
    pub(crate) settings: SettingsSection,
    pub(crate) activation: Activation,
}

/// A native write may have succeeded even when the response or readback failed.
pub(crate) fn save_unknown() -> AppError {
    AppError::conflict(
        "server.save_unknown",
        "The write may have been saved; read settings before retrying. Activation is unknown",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn omitted_set_and_clear_have_distinct_native_patches() {
        let patch: SettingsPatch = serde_json::from_value(json!({"section":"jmap","changes":{"maxRequestSize":12345,"maxConcurrentUploads":null}})).unwrap();
        assert_eq!(
            patch.patch().unwrap(),
            json!({"maxRequestSize":12345,"maxConcurrentUploads":null})
        );
        assert_eq!(patch.object(), "Jmap");
        assert!(
            serde_json::from_value::<SettingsPatch>(
                json!({"section":"jmap","changes":{"webPushKey":"private"}})
            )
            .is_err()
        );
    }

    #[test]
    fn unsafe_values_and_empty_changes_are_rejected() {
        for changes in [
            json!({}),
            json!({"maxRequestSize":null}),
            json!({"maxRequestSize":0}),
            json!({"maxRequestSize":MAX_SAFE_INTEGER + 1}),
            json!({"maxMethodCalls":7}),
        ] {
            let patch: SettingsPatch =
                serde_json::from_value(json!({"section":"jmap","changes":changes})).unwrap();
            assert!(patch.patch().is_err());
        }
        for rate in [
            json!({"count":0,"period":1}),
            json!({"count":1_000_001,"period":1}),
            json!({"count":1,"period":0}),
        ] {
            let patch: SettingsPatch = serde_json::from_value(
                json!({"section":"http","changes":{"rateLimitAnonymous":rate}}),
            )
            .unwrap();
            assert!(patch.patch().is_err());
        }
    }

    #[test]
    fn readback_strips_unexposed_fields_and_requires_complete_native_projection() {
        let section = SettingsPatch::Http(HttpSettings::default());
        let read = section.readback(&json!({"rateLimitAuthenticated":null,"rateLimitAnonymous":{"count":2,"period":5000},"private":"PRIVATE_NATIVE_SENTINEL"})).unwrap();
        assert!(
            !serde_json::to_string(&read)
                .unwrap()
                .contains("PRIVATE_NATIVE_SENTINEL")
        );
        assert!(
            section
                .readback(&json!({"rateLimitAuthenticated":null}))
                .is_err()
        );
    }

    #[test]
    fn native_readback_enforces_each_property_minimum() {
        let section = SettingsPatch::Jmap(JmapSettings::default());
        assert!(section.readback(&json!({"maxRequestSize":1,"maxConcurrentRequests":null,"maxUploadSize":1,"maxConcurrentUploads":null,"maxMethodCalls":7})).is_err());
    }

    #[test]
    fn imap_stock_fields_round_trip_and_old_names_are_rejected() {
        let changes = json!({"maxConcurrentConnections":16,"rateLimit":{"count":2000,"period":60_000},"maxRequestSize":52_428_800,"anonymousTimeout":60_000,"authenticatedTimeout":1_800_000,"idleTimeout":1_800_000});
        let section: SettingsPatch =
            serde_json::from_value(json!({"section":"imap","changes":changes})).unwrap();
        assert_eq!(section.patch().unwrap(), changes);
        let read = section.readback(&changes).unwrap();
        assert_eq!(serde_json::to_value(read).unwrap()["changes"], changes);
        assert!(
            serde_json::from_value::<SettingsPatch>(
                json!({"section":"imap","changes":{"maxConcurrent":16}})
            )
            .is_err()
        );
    }

    #[test]
    fn retention_email_archive_duration_round_trips() {
        let changes = json!({"archiveDeletedEmailsFor":86_400_000});
        let section: SettingsPatch =
            serde_json::from_value(json!({"section":"retention","changes":changes})).unwrap();
        assert_eq!(section.patch().unwrap(), changes);
        let mut native = serde_json::Map::new();
        for property in section.properties() {
            native.insert((*property).to_string(), Value::Null);
        }
        native.insert("archiveDeletedEmailsFor".into(), json!(86_400_000));
        let read = section.readback(&Value::Object(native)).unwrap();
        assert_eq!(
            serde_json::to_value(read).unwrap()["changes"]["archiveDeletedEmailsFor"],
            json!(86_400_000)
        );
        let null_read = section
            .readback(&Value::Object(
                section
                    .properties()
                    .iter()
                    .map(|property| ((*property).to_string(), Value::Null))
                    .collect(),
            ))
            .unwrap();
        assert_eq!(
            serde_json::to_value(null_read).unwrap()["changes"]["archiveDeletedEmailsFor"],
            Value::Null
        );
        assert!(
            serde_json::from_value::<SettingsPatch>(
                json!({"section":"retention","changes":{"archiveDeletedItemsFor":86_400_000}})
            )
            .is_err()
        );
    }

    #[test]
    fn openapi_property_names_match_the_wire_projection() {
        let document = serde_json::to_value(crate::routes::openapi()).unwrap();
        for (schema, section) in [
            ("JmapSettings", SettingsPatch::Jmap(JmapSettings::default())),
            ("ImapSettings", SettingsPatch::Imap(ImapSettings::default())),
            ("HttpSettings", SettingsPatch::Http(HttpSettings::default())),
            (
                "RetentionSettings",
                SettingsPatch::Retention(RetentionSettings::default()),
            ),
        ] {
            let properties = document["components"]["schemas"][schema]["properties"]
                .as_object()
                .unwrap();
            assert_eq!(properties.len(), section.properties().len());
            for property in section.properties() {
                assert!(
                    properties.contains_key(*property),
                    "{schema}: missing {property}"
                );
            }
        }
    }

    #[test]
    fn listener_projection_drops_names_keys_and_rejects_unknown_protocols() {
        let native = json!({"protocol":"http","bind":{"127.0.0.1:8080":true},"useTls":true,"implicitTls":false,"maxConnections":null,"name":"PRIVATE_NATIVE_SENTINEL","privateKey":"PRIVATE_NATIVE_SENTINEL"});
        let projected = ListenerView::from_native(&native).unwrap();
        assert!(projected.use_tls);
        assert!(!projected.implicit_tls);
        let mut missing = native.clone();
        missing.as_object_mut().unwrap().remove("implicitTls");
        assert!(ListenerView::from_native(&missing).is_err());
        assert!(
            !serde_json::to_string(&projected)
                .unwrap()
                .contains("PRIVATE_NATIVE_SENTINEL")
        );
        let mut unknown = native;
        for protocol in ["smtp", "lmtp", "http", "imap", "pop3", "manageSieve"] {
            unknown["protocol"] = json!(protocol);
            let projected = ListenerView::from_native(&unknown).unwrap();
            assert_eq!(
                serde_json::to_value(projected).unwrap()["protocol"],
                protocol
            );
        }
        unknown["protocol"] = json!("PRIVATE_NATIVE_SENTINEL");
        assert!(ListenerView::from_native(&unknown).is_err());
    }
}
