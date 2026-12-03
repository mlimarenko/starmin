//! Numeric SMTP fallbacks, without exposing or replacing native expressions.
//! Native expression defaults are `else` leaves; duration values are milliseconds.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use utoipa::ToSchema;

use super::{MAX_SAFE_INTEGER, invalid};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NumericFallback {
    pub(crate) value: Option<u64>,
    pub(crate) conditional: bool,
    pub(crate) complex: bool,
}

/// Replacing a nonliteral default requires an explicit, per-field acknowledgement.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NumericChange {
    pub(crate) value: u64,
    #[serde(default)]
    pub(crate) replace_complex: bool,
}

fn native_invalid() -> AppError {
    AppError::upstream("native SMTP settings response invalid")
}

fn supplied<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

fn literal(value: &str, duration: bool) -> Option<u64> {
    let value = value.trim();
    let digit_count = value.bytes().take_while(u8::is_ascii_digit).count();
    if digit_count == 0 {
        return None;
    }
    let (digits, suffix) = value.split_at(digit_count);
    let multiplier = match (duration, suffix) {
        (_, "") | (true, "ms") => 1,
        (true, "s") => 1_000,
        (true, "m") => 60_000,
        (true, "h") => 3_600_000,
        (true, "d") => 86_400_000,
        _ => return None,
    };
    digits
        .parse::<u64>()
        .ok()?
        .checked_mul(multiplier)
        .filter(|value| (1..=MAX_SAFE_INTEGER).contains(value))
}

fn fallback(native: &Value, property: &str, duration: bool) -> AppResult<NumericFallback> {
    let expression = native
        .get(property)
        .and_then(Value::as_object)
        .ok_or_else(native_invalid)?;
    let branches = expression
        .get("match")
        .and_then(Value::as_object)
        .ok_or_else(native_invalid)?;
    let default = expression
        .get("else")
        .and_then(Value::as_str)
        .ok_or_else(native_invalid)?;
    let value = literal(default, duration);
    Ok(NumericFallback {
        value,
        conditional: !branches.is_empty(),
        complex: value.is_none(),
    })
}

fn change(
    patch: &mut Map<String, Value>,
    native: &Value,
    property: &str,
    duration: bool,
    change: &NumericChange,
) -> AppResult<()> {
    if !(1..=MAX_SAFE_INTEGER).contains(&change.value) {
        return Err(invalid());
    }
    let current = fallback(native, property, duration)?;
    if current.complex && !change.replace_complex {
        return Err(invalid());
    }
    if current.value != Some(change.value) {
        // Registry property-pointer patches leave match order and unknown leaves intact.
        patch.insert(
            format!("{property}/else"),
            Value::String(change.value.to_string()),
        );
    }
    Ok(())
}

macro_rules! smtp_settings {
    ($read:ident, $changes:ident { $($field:ident => ($wire:literal, $duration:literal)),+ $(,)? }) => {
        #[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub(crate) struct $read {
            $(#[serde(rename = $wire)]
            #[schema(rename = $wire)]
            pub(crate) $field: NumericFallback,)+
        }

        impl $read {
            pub(crate) const PROPERTIES: &'static [&'static str] = &[$($wire),+];

            pub(crate) fn from_native(native: &Value) -> AppResult<Self> {
                Ok(Self { $($field: fallback(native, $wire, $duration)?,)+ })
            }
        }

        #[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub(crate) struct $changes {
            $(#[serde(rename = $wire, default, deserialize_with = "supplied", skip_serializing_if = "Option::is_none")]
            #[schema(rename = $wire)]
            pub(crate) $field: Option<NumericChange>,)+
        }

        impl $changes {
            /// Returns only dirty native `property/else` leaves. Empty patches are rejected.
            pub(crate) fn patch(&self, native: &Value) -> AppResult<Value> {
                let mut patch = Map::new();
                $(if let Some(value) = &self.$field {
                    change(&mut patch, native, $wire, $duration, value)?;
                })+
                if patch.is_empty() { return Err(invalid()); }
                Ok(Value::Object(patch))
            }
        }
    };
}

smtp_settings!(SmtpSessionSettings, SmtpSessionChanges {
    max_duration => ("maxDuration", true),
    timeout => ("idleTimeout", true),
    transfer_limit => ("transferLimit", false),
});

smtp_settings!(SmtpDataSettings, SmtpDataChanges {
    messages => ("maxMessages", false),
    received_headers => ("maxReceivedHeaders", false),
    message_size => ("maxMessageSize", false),
});

smtp_settings!(SmtpRcptSettings, SmtpRcptChanges {
    max_failures => ("maxFailures", false),
    wait_on_fail => ("waitOnFail", true),
    max_recipients => ("maxRecipients", false),
});

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SystemSettings {
    pub(crate) max_connections: u64,
}

impl SystemSettings {
    pub(crate) const PROPERTIES: &'static [&'static str] = &["maxConnections"];

    pub(crate) fn from_native(native: &Value) -> AppResult<Self> {
        let max_connections = native
            .get("maxConnections")
            .and_then(Value::as_u64)
            .filter(|value| (1..=MAX_SAFE_INTEGER).contains(value))
            .ok_or_else(native_invalid)?;
        Ok(Self { max_connections })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SystemChanges {
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) max_connections: Option<u64>,
}

impl SystemChanges {
    pub(crate) fn patch(&self, native: &Value) -> AppResult<Value> {
        let current = SystemSettings::from_native(native)?;
        let mut patch = Map::new();
        if let Some(value) = self.max_connections {
            if !(1..=MAX_SAFE_INTEGER).contains(&value) {
                return Err(invalid());
            }
            if value != current.max_connections {
                patch.insert("maxConnections".into(), Value::from(value));
            }
        }
        if patch.is_empty() {
            return Err(invalid());
        }
        Ok(Value::Object(patch))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session() -> Value {
        json!({
            "maxDuration": {"match": {}, "else": "10m"},
            "idleTimeout": {"match": {"0": {"if": "is_tls", "then": "20m"}}, "else": "5m", "unknown": true},
            "transferLimit": {"match": {}, "else": "262144000"},
            "unexposed": "preserved"
        })
    }

    #[test]
    fn projection_reports_literal_conditional_and_complex_defaults_without_expressions() {
        let mut native = session();
        let settings = SmtpSessionSettings::from_native(&native).unwrap();
        assert_eq!(settings.max_duration.value, Some(600_000));
        assert!(settings.timeout.conditional);
        assert!(!settings.timeout.complex);
        native["idleTimeout"]["else"] = json!("custom_function()");
        let settings = SmtpSessionSettings::from_native(&native).unwrap();
        assert_eq!(settings.timeout.value, None);
        assert!(settings.timeout.complex);
        assert!(
            !serde_json::to_string(&settings)
                .unwrap()
                .contains("custom_function")
        );
    }

    #[test]
    fn dirty_patch_changes_only_default_leaf_preserving_native_branches_and_unknowns() {
        let native = session();
        let before = native.clone();
        let changes: SmtpSessionChanges = serde_json::from_value(json!({
            "maxDuration": {"value": 600_000}, "idleTimeout": {"value": 900_000}
        }))
        .unwrap();
        assert_eq!(
            changes.patch(&native).unwrap(),
            json!({"idleTimeout/else": "900000"})
        );
        assert_eq!(native, before);
        assert_eq!(native["idleTimeout"]["match"]["0"]["then"], "20m");
    }

    #[test]
    fn custom_default_replacement_requires_explicit_intent() {
        let mut native = session();
        native["idleTimeout"]["else"] = json!("custom_function()");
        let mut changes: SmtpSessionChanges =
            serde_json::from_value(json!({"idleTimeout": {"value": 10}})).unwrap();
        assert!(changes.patch(&native).is_err());
        changes.timeout.as_mut().unwrap().replace_complex = true;
        assert_eq!(
            changes.patch(&native).unwrap(),
            json!({"idleTimeout/else": "10"})
        );
    }

    #[test]
    fn all_smtp_sections_use_else_leaf_patches() {
        let data = json!({"maxMessages": {"match": {}, "else": "10"}, "maxReceivedHeaders": {"match": {}, "else": "50"}, "maxMessageSize": {"match": {}, "else": "1000"}});
        let rcpt = json!({"maxFailures": {"match": {}, "else": "10"}, "waitOnFail": {"match": {}, "else": "1s"}, "maxRecipients": {"match": {}, "else": "100"}});
        assert_eq!(
            SmtpDataSettings::from_native(&data)
                .unwrap()
                .message_size
                .value,
            Some(1000)
        );
        assert_eq!(
            SmtpRcptSettings::from_native(&rcpt)
                .unwrap()
                .wait_on_fail
                .value,
            Some(1000)
        );
        let changes: SmtpDataChanges =
            serde_json::from_value(json!({"maxMessages": {"value": 20}})).unwrap();
        assert_eq!(
            changes.patch(&data).unwrap(),
            json!({"maxMessages/else": "20"})
        );
        let changes: SmtpRcptChanges =
            serde_json::from_value(json!({"waitOnFail": {"value": 2000}})).unwrap();
        assert_eq!(
            changes.patch(&rcpt).unwrap(),
            json!({"waitOnFail/else": "2000"})
        );
    }

    #[test]
    fn invalid_input_bounds_and_noop_patches_are_rejected() {
        for value in [0, MAX_SAFE_INTEGER + 1] {
            let changes: SmtpSessionChanges =
                serde_json::from_value(json!({"idleTimeout": {"value": value}})).unwrap();
            assert!(changes.patch(&session()).is_err());
        }
        for input in [
            json!({"idleTimeout": {"value": "expression"}}),
            json!({"idleTimeout": {"value": -1}}),
            json!({"unexposed": 1}),
        ] {
            assert!(serde_json::from_value::<SmtpSessionChanges>(input).is_err());
        }
        assert!(SmtpSessionChanges::default().patch(&session()).is_err());
        let changes: SmtpSessionChanges =
            serde_json::from_value(json!({"idleTimeout": {"value": 300_000}})).unwrap();
        assert!(changes.patch(&session()).is_err());
        assert!(
            fallback(
                &json!({"idleTimeout": {"match": {}, "default": "1"}}),
                "idleTimeout",
                true
            )
            .is_err()
        );
        // Native expressions encode the ordered branch list as a keyed object, not an array.
        assert!(
            fallback(
                &json!({"idleTimeout": {"match": [], "else": "1s"}}),
                "idleTimeout",
                true
            )
            .is_err()
        );
    }

    #[test]
    fn system_patch_preserves_unexposed_fields_and_rejects_controls_without_runtime_consumers() {
        let native = json!({"maxConnections": 8192, "threadPoolSize": 4, "unexposed": true});
        // Native threadPoolSize is stored but has no runtime consumer in the supported version.
        for value in [json!(null), json!(4)] {
            assert!(
                serde_json::from_value::<SystemChanges>(json!({"threadPoolSize": value})).is_err()
            );
        }
        let changes: SystemChanges =
            serde_json::from_value(json!({"maxConnections": 9000})).unwrap();
        assert_eq!(
            changes.patch(&native).unwrap(),
            json!({"maxConnections": 9000})
        );
        assert_eq!(
            SystemSettings::from_native(&native)
                .unwrap()
                .max_connections,
            8192
        );
        assert!(SystemChanges::default().patch(&native).is_err());
        for value in [0, MAX_SAFE_INTEGER + 1] {
            let changes: SystemChanges =
                serde_json::from_value(json!({"maxConnections": value})).unwrap();
            assert!(changes.patch(&native).is_err());
        }
        assert!(serde_json::from_value::<SystemChanges>(json!({"maxConnections": null})).is_err());
        assert!(SystemSettings::from_native(&json!({"maxConnections": 1})).is_ok());
    }
}
