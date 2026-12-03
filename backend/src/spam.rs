//! Global spam-filter configuration, read and written in Stalwart's own registry.
//!
//! The panel keeps no copy: `x:SpamSettings` and its companion registry objects are the
//! only truth. Reads use `<object>/get`, changes use `<object>/set`; both go through the
//! service account and every change passes `audit::run` in [`crate::routes::spam`].
//!
//! Native registry properties use `camelCase`; the panel's REST model uses `snake_case`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::error::{AppError, AppResult};

mod mutations;
pub(crate) use mutations::*;

/// Native properties of `x:SpamSettings` this panel reads and writes.
pub(crate) const SETTINGS_PROPERTIES: &[&str] = &[
    "enable",
    "trustContacts",
    "trustReplies",
    "greylistFor",
    "scoreSpam",
    "scoreReject",
    "scoreDiscard",
    "spamFilterRulesUrl",
];

/// Native score bounds (`x:SpamSettings` `scoreSpam`/`scoreReject`/`scoreDiscard`).
const SCORE_MIN: f64 = -100.0;
const SCORE_MAX: f64 = 100.0;

/// Global anti-spam thresholds and trust toggles (`x:SpamSettings`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub(crate) struct SpamSettings {
    /// Whether the native spam filter runs at all.
    pub(crate) enable: bool,
    /// Never classify mail from a sender in the recipient's address book.
    pub(crate) trust_contacts: bool,
    /// Never classify a reply to a message the recipient sent.
    pub(crate) trust_replies: bool,
    /// Milliseconds an unknown sender stays grey-listed; `None` disables grey-listing.
    pub(crate) greylist_for_ms: Option<u64>,
    /// Score at or above which a message is marked as spam.
    pub(crate) score_spam: f64,
    /// Score above which a message is rejected.
    pub(crate) score_reject: f64,
    /// Score above which a message is discarded.
    pub(crate) score_discard: f64,
    /// Where the filter rules are fetched from; `None` keeps Stalwart's default URL.
    pub(crate) spam_filter_rules_url: Option<String>,
}

impl SpamSettings {
    /// Reject values Stalwart would refuse, before anything is written.
    pub(crate) fn validate(&self) -> AppResult<()> {
        for (name, score) in [
            ("score_spam", self.score_spam),
            ("score_reject", self.score_reject),
            ("score_discard", self.score_discard),
        ] {
            if !score.is_finite() || !(SCORE_MIN..=SCORE_MAX).contains(&score) {
                return Err(AppError::invalid(
                    "spam.score_range",
                    format!("{name} must be a finite number between {SCORE_MIN} and {SCORE_MAX}"),
                ));
            }
        }
        if self.greylist_for_ms == Some(0) {
            return Err(AppError::invalid(
                "spam.greylist_duration",
                "the grey-listing duration must be greater than zero",
            ));
        }
        if let Some(url) = &self.spam_filter_rules_url
            && url.is_empty()
        {
            // Native `SpamSettings::validate` rejects only an empty rules URL
            // (`resources/schema` `x:SpamSettings`); the panel must not invent a stricter rule.
            return Err(AppError::invalid(
                "spam.rules_url",
                "the rules URL must not be empty when set",
            ));
        }
        Ok(())
    }

    /// Stalwart's documented defaults for a first explicit `x:SpamSettings`
    /// (`resources/schema/schema.json.gz`, `x:SpamSettings.defaults`).
    ///
    /// A server with no explicit configuration does not expose the effective values
    /// (`x:SpamSettings/get` returns an empty list), so these are offered as the starting
    /// point of a first explicit save, never presented as the live state.
    pub(crate) fn native_defaults() -> Self {
        Self {
            enable: true,
            trust_contacts: true,
            trust_replies: true,
            greylist_for_ms: None,
            score_spam: 5.0,
            score_reject: 0.0,
            score_discard: 0.0,
            spam_filter_rules_url: Some(
                "https://github.com/stalwartlabs/spam-filter/releases/latest/download/spam-filter-rules.json.gz"
                    .to_owned(),
            ),
        }
    }

    /// Parse a native `x:SpamSettings` object.
    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        Ok(Self {
            enable: required_bool(value, "enable")?,
            trust_contacts: required_bool(value, "trustContacts")?,
            trust_replies: required_bool(value, "trustReplies")?,
            greylist_for_ms: value["greylistFor"].as_u64(),
            score_spam: required_f64(value, "scoreSpam")?,
            score_reject: required_f64(value, "scoreReject")?,
            score_discard: required_f64(value, "scoreDiscard")?,
            spam_filter_rules_url: value["spamFilterRulesUrl"].as_str().map(str::to_owned),
        })
    }

    /// The `update` body of `x:SpamSettings/set` for this object.
    ///
    /// Only the whitelisted native properties are sent; every other property of the
    /// singleton is left untouched by Stalwart's patch semantics.
    pub(crate) fn to_native_update(&self) -> Value {
        json!({
            "enable": self.enable,
            "trustContacts": self.trust_contacts,
            "trustReplies": self.trust_replies,
            "greylistFor": self.greylist_for_ms,
            "scoreSpam": self.score_spam,
            "scoreReject": self.score_reject,
            "scoreDiscard": self.score_discard,
            "spamFilterRulesUrl": self.spam_filter_rules_url,
        })
    }
}

/// A native expression branch, kept in evaluation order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpamExpressionBranch {
    pub(crate) condition: String,
    pub(crate) value: String,
}

/// The native expression's ordered branches and fallback, without evaluating it in the panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpamExpression {
    pub(crate) branches: Vec<SpamExpressionBranch>,
    pub(crate) otherwise: String,
}

impl SpamExpression {
    /// Preserve branch order; Stalwart compiles expressions before committing a write.
    pub(crate) fn to_native(&self) -> AppResult<Value> {
        let valid =
            |value: &str| !value.trim().is_empty() && value.len() <= 8192 && !value.contains('\0');
        if self.branches.len() > 64
            || !valid(&self.otherwise)
            || self
                .branches
                .iter()
                .any(|branch| !valid(&branch.condition) || !valid(&branch.value))
        {
            return Err(AppError::invalid(
                "spam.expression_invalid",
                "use at most 64 branches with nonempty expressions of at most 8192 bytes",
            ));
        }
        let branches: serde_json::Map<String, Value> = self
            .branches
            .iter()
            .enumerate()
            .map(|(index, branch)| {
                (
                    index.to_string(),
                    json!({"if": branch.condition, "then": branch.value}),
                )
            })
            .collect();
        Ok(json!({"match": branches, "else": self.otherwise}))
    }

    fn optional(value: &Value, property: &str) -> AppResult<Option<Self>> {
        let Some(expression) = value.get(property).filter(|value| !value.is_null()) else {
            return Ok(None);
        };
        // Stalwart's List<ExpressionMatch> is an object keyed by numeric u32 indices.
        // JSON object iteration is lexical; sort numerically so branch 2 precedes branch 10.
        let mut branches = expression["match"]
            .as_object()
            .ok_or_else(|| AppError::upstream("Native expression has no branch map"))?
            .iter()
            .map(|(key, branch)| {
                let index = key.parse::<u32>().map_err(|_| {
                    AppError::upstream("Native expression has an invalid branch index")
                })?;
                if key != &index.to_string() {
                    return Err(AppError::upstream(
                        "Native expression has a non-canonical branch index",
                    ));
                }
                Ok((
                    index,
                    SpamExpressionBranch {
                        condition: required_str(branch, "if")?.to_owned(),
                        value: required_str(branch, "then")?.to_owned(),
                    },
                ))
            })
            .collect::<AppResult<Vec<_>>>()?;
        branches.sort_unstable_by_key(|(index, _)| *index);
        Ok(Some(Self {
            branches: branches.into_iter().map(|(_, branch)| branch).collect(),
            otherwise: required_str(expression, "else")?.to_owned(),
        }))
    }
}

/// One native filter rule (`x:SpamRule` union: `Any`/`Url`/`Domain`/`Email`/`Ip`/`Header`/`Body`).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub(crate) struct SpamRule {
    pub(crate) id: String,
    /// Native variant name (the object's `@type`).
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) enable: bool,
    pub(crate) priority: i64,
    pub(crate) description: Option<String>,
    pub(crate) condition: Option<SpamExpression>,
}

impl SpamRule {
    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        Ok(Self {
            id: required_str(value, "id")?.to_owned(),
            kind: variant_of(value),
            name: required_str(value, "name")?.to_owned(),
            enable: required_bool(value, "enable")?,
            priority: value["priority"].as_i64().unwrap_or_default(),
            description: value["description"].as_str().map(str::to_owned),
            condition: SpamExpression::optional(value, "condition")?,
        })
    }
}

/// Editable rule properties. Omission leaves a property untouched; only description
/// accepts null. Never serialize the read projection into a native replacement object.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpamRulePatch {
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub(crate) description: PatchField<Option<String>>,
    #[serde(default)]
    #[schema(value_type = Option<i64>, minimum = -99999, maximum = 99999, nullable = false)]
    pub(crate) priority: PatchField<i64>,
    #[serde(default)]
    #[schema(value_type = Option<bool>, nullable = false)]
    pub(crate) enable: PatchField<bool>,
    #[serde(default)]
    #[schema(value_type = Option<SpamExpression>, nullable = false)]
    pub(crate) condition: PatchField<SpamExpression>,
}

/// Presence belongs to the patch, nullability to the native property's type.
#[derive(Debug, Clone, Default)]
pub(crate) enum PatchField<T> {
    #[default]
    Missing,
    Set(T),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for PatchField<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(Self::Set)
    }
}

impl SpamRulePatch {
    pub(crate) fn to_native_update(&self) -> AppResult<Value> {
        let mut update = serde_json::Map::new();
        if let PatchField::Set(description) = &self.description {
            if description.as_ref().is_some_and(String::is_empty) {
                return Err(AppError::invalid(
                    "spam.patch_invalid",
                    "description must not be empty; use null to clear it",
                ));
            }
            update.insert("description".into(), json!(description));
        }
        if let PatchField::Set(priority) = self.priority {
            if !(-99999..=99999).contains(&priority) {
                return Err(AppError::invalid(
                    "spam.patch_invalid",
                    "priority must be between -99999 and 99999",
                ));
            }
            update.insert("priority".into(), json!(priority));
        }
        if let PatchField::Set(enable) = self.enable {
            update.insert("enable".into(), json!(enable));
        }
        if let PatchField::Set(condition) = &self.condition {
            update.insert("condition".into(), condition.to_native()?);
        }
        if update.is_empty() {
            return Err(AppError::invalid(
                "spam.patch_empty",
                "submit at least one editable property",
            ));
        }
        Ok(Value::Object(update))
    }
}

/// One native score tag (`x:SpamTag` union: `Score`/`Discard`/`Reject`).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub(crate) struct SpamTag {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) tag: String,
    /// Present for the `Score` variant only.
    pub(crate) score: Option<f64>,
}

impl SpamTag {
    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        Ok(Self {
            id: required_str(value, "id")?.to_owned(),
            kind: variant_of(value),
            tag: required_str(value, "tag")?.to_owned(),
            score: value["score"].as_f64(),
        })
    }
}

/// One native DNSBL server (`x:SpamDnsblServer` union).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub(crate) struct DnsblServer {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) enable: bool,
    pub(crate) description: Option<String>,
    pub(crate) zone: Option<SpamExpression>,
    pub(crate) tag: Option<SpamExpression>,
}

impl DnsblServer {
    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        Ok(Self {
            id: required_str(value, "id")?.to_owned(),
            kind: variant_of(value),
            name: required_str(value, "name")?.to_owned(),
            enable: required_bool(value, "enable")?,
            description: value["description"].as_str().map(str::to_owned),
            zone: SpamExpression::optional(value, "zone")?,
            tag: SpamExpression::optional(value, "tag")?,
        })
    }
}

/// Query-limit settings of `x:SpamDnsblSettings`.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub(crate) struct DnsblSettings {
    /// Maximum DNSBL checks for IP addresses.
    pub(crate) ip: u64,
    /// Maximum DNSBL checks for domain names.
    pub(crate) domain: u64,
    /// Maximum DNSBL checks for E-mail addresses.
    pub(crate) email: u64,
    /// Maximum DNSBL checks for URLs.
    pub(crate) url: u64,
}

impl DnsblSettings {
    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        Ok(Self {
            ip: required_u64(value, "ipLimit")?,
            domain: required_u64(value, "domainLimit")?,
            email: required_u64(value, "emailLimit")?,
            url: required_u64(value, "urlLimit")?,
        })
    }
}

/// One native file-extension rule (`x:SpamFileExtension`).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub(crate) struct FileExtension {
    pub(crate) id: String,
    pub(crate) extension: String,
    pub(crate) is_bad: bool,
    pub(crate) is_archive: bool,
    pub(crate) is_nz: bool,
    pub(crate) content_types: Vec<String>,
}

impl FileExtension {
    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        let mut content_types: Vec<String> = value["contentTypes"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        content_types.sort();
        Ok(Self {
            id: required_str(value, "id")?.to_owned(),
            extension: required_str(value, "extension")?.to_owned(),
            is_bad: required_bool(value, "isBad")?,
            is_archive: required_bool(value, "isArchive")?,
            is_nz: required_bool(value, "isNz")?,
            content_types,
        })
    }
}

/// Training and auto-learning settings of `x:SpamClassifier`.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub(crate) struct SpamClassifier {
    pub(crate) model: SpamClassifierModel,
    pub(crate) hold_samples_for_ms: u64,
    pub(crate) train_frequency_ms: Option<u64>,
    pub(crate) reservoir_capacity: u64,
    pub(crate) min_ham_samples: u64,
    pub(crate) min_spam_samples: u64,
    pub(crate) learn_ham_from_card: bool,
    pub(crate) learn_ham_from_reply: bool,
    pub(crate) learn_spam_from_traps: bool,
    pub(crate) learn_spam_from_rbl_hits: u64,
}

impl SpamClassifier {
    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        Ok(Self {
            hold_samples_for_ms: required_u64(value, "holdSamplesFor")?,
            model: SpamClassifierModel::from_native(&value["model"])?,
            train_frequency_ms: value["trainInterval"].as_u64(),
            reservoir_capacity: required_u64(value, "reservoirCapacity")?,
            min_ham_samples: required_u64(value, "minHamSamples")?,
            min_spam_samples: required_u64(value, "minSpamSamples")?,
            learn_ham_from_card: required_bool(value, "learnHamFromCard")?,
            learn_ham_from_reply: required_bool(value, "learnHamFromReply")?,
            learn_spam_from_traps: required_bool(value, "learnSpamFromTraps")?,
            learn_spam_from_rbl_hits: required_u64(value, "learnSpamFromRblHits")?,
        })
    }
}

/// Settings of `x:SpamPyzor`.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub(crate) struct SpamPyzor {
    pub(crate) enable: bool,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) timeout_ms: u64,
    pub(crate) ratio: f64,
    pub(crate) allow_count: u64,
    pub(crate) block_count: u64,
}

impl SpamPyzor {
    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        let port = required_u64(value, "port")?;
        Ok(Self {
            enable: required_bool(value, "enable")?,
            host: required_str(value, "host")?.to_owned(),
            port: u16::try_from(port)
                .map_err(|_| AppError::upstream("x:SpamPyzor port is out of range"))?,
            timeout_ms: required_u64(value, "timeout")?,
            ratio: required_f64(value, "ratio")?,
            allow_count: required_u64(value, "allowCount")?,
            block_count: required_u64(value, "blockCount")?,
        })
    }
}

/// Single-model response shape; stock `SpamAi` model tiers cannot be projected into it.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub(crate) struct LlmView {
    pub(crate) configured: bool,
    pub(crate) enabled: bool,
    pub(crate) model_id: Option<String>,
    pub(crate) model_name: Option<String>,
}

/// The native variant name (`@type`) of a union object, or `unknown` when absent.
fn variant_of(value: &Value) -> String {
    value["@type"].as_str().unwrap_or("unknown").to_owned()
}

fn required_str<'a>(value: &'a Value, key: &str) -> AppResult<&'a str> {
    value[key]
        .as_str()
        .ok_or_else(|| AppError::upstream(format!("native object has no string {key}")))
}

fn required_bool(value: &Value, key: &str) -> AppResult<bool> {
    value[key]
        .as_bool()
        .ok_or_else(|| AppError::upstream(format!("native object has no boolean {key}")))
}

fn required_u64(value: &Value, key: &str) -> AppResult<u64> {
    value[key]
        .as_u64()
        .ok_or_else(|| AppError::upstream(format!("native object has no number {key}")))
}

fn required_f64(value: &Value, key: &str) -> AppResult<f64> {
    value[key]
        .as_f64()
        .ok_or_else(|| AppError::upstream(format!("native object has no number {key}")))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rule_patch_preserves_presence_and_native_bounds() {
        for (body, native) in [
            (json!({"enable": false}), json!({"enable": false})),
            (json!({"priority": -99999}), json!({"priority": -99999})),
            (json!({"priority": 99999}), json!({"priority": 99999})),
            (json!({"description": null}), json!({"description": null})),
            (
                json!({"description": "Example"}),
                json!({"description": "Example"}),
            ),
        ] {
            let patch: SpamRulePatch = serde_json::from_value(body).unwrap();
            assert_eq!(patch.to_native_update().unwrap(), native);
        }
        for body in [
            json!({}),
            json!({"description": ""}),
            json!({"priority": -100_000}),
            json!({"priority": 100_000}),
        ] {
            let patch: SpamRulePatch = serde_json::from_value(body).unwrap();
            assert!(patch.to_native_update().is_err());
        }
        for body in [
            json!({"enable": null}),
            json!({"priority": null}),
            json!({"priority": 0.5}),
            json!({"@type": "Any"}),
            json!({"name": "READONLY"}),
            json!({"condition": {}}),
            json!({"subjects": []}),
            json!({"unknown": true}),
        ] {
            assert!(serde_json::from_value::<SpamRulePatch>(body).is_err());
        }
    }
    use serde_json::json;

    use super::*;

    fn settings() -> SpamSettings {
        SpamSettings {
            enable: true,
            trust_contacts: true,
            trust_replies: false,
            greylist_for_ms: Some(300_000),
            score_spam: 5.0,
            score_reject: 10.0,
            score_discard: 15.0,
            spam_filter_rules_url: Some("https://example.org/rules.json.gz".to_owned()),
        }
    }

    #[test]
    fn settings_round_trip_uses_the_native_wire_names() {
        let value = settings().to_native_update();
        assert_eq!(value["trustContacts"], json!(true));
        assert_eq!(value["trustReplies"], json!(false));
        assert_eq!(value["greylistFor"], json!(300_000));
        assert_eq!(value["scoreSpam"], json!(5.0));
        assert_eq!(
            value["spamFilterRulesUrl"],
            json!("https://example.org/rules.json.gz")
        );
        // An alias from the plan would silently be ignored by Stalwart: prove the native key.
        assert!(value.get("greylist_for").is_none());

        let parsed = SpamSettings::from_native(&value).unwrap();
        assert_eq!(parsed, settings());
    }

    #[test]
    fn nullable_native_fields_map_to_none() {
        let value = json!({
            "enable": false,
            "trustContacts": false,
            "trustReplies": false,
            "greylistFor": null,
            "scoreSpam": 0.0,
            "scoreReject": 0.0,
            "scoreDiscard": 0.0,
            "spamFilterRulesUrl": null,
        });
        let parsed = SpamSettings::from_native(&value).unwrap();
        assert_eq!(parsed.greylist_for_ms, None);
        assert_eq!(parsed.spam_filter_rules_url, None);
        assert_eq!(parsed.to_native_update()["greylistFor"], Value::Null);
    }

    #[test]
    fn validation_rejects_out_of_range_scores_and_bad_urls() {
        let mut over = settings();
        over.score_spam = 100.5;
        assert_eq!(over.validate().unwrap_err().code(), "spam.score_range");

        let mut not_finite = settings();
        not_finite.score_reject = f64::INFINITY;
        assert_eq!(
            not_finite.validate().unwrap_err().code(),
            "spam.score_range"
        );

        let mut zero_greylist = settings();
        zero_greylist.greylist_for_ms = Some(0);
        assert_eq!(
            zero_greylist.validate().unwrap_err().code(),
            "spam.greylist_duration"
        );

        // Native `SpamSettings::validate` rejects an empty rules URL and nothing else: a
        // non-http scheme is accepted, so the panel must not refuse it either.
        let mut empty_url = settings();
        empty_url.spam_filter_rules_url = Some(String::new());
        assert_eq!(empty_url.validate().unwrap_err().code(), "spam.rules_url");

        let mut ftp_url = settings();
        ftp_url.spam_filter_rules_url = Some("ftp://example.org/rules".to_owned());
        assert!(ftp_url.validate().is_ok());

        assert!(settings().validate().is_ok());
    }

    #[test]
    fn native_defaults_are_the_documented_ones_and_validate() {
        let defaults = SpamSettings::native_defaults();
        assert!(defaults.validate().is_ok());
        assert!(defaults.enable && defaults.trust_contacts && defaults.trust_replies);
        assert_eq!(defaults.greylist_for_ms, None);
        assert!(
            defaults
                .spam_filter_rules_url
                .as_deref()
                .is_some_and(|u| u.starts_with("https://"))
        );
        // Compare through JSON: a strict `f64` comparison is what `clippy::float_cmp` forbids.
        let value = serde_json::to_value(&defaults).unwrap();
        assert_eq!(value["score_spam"], json!(5.0));
        assert_eq!(value["score_reject"], json!(0.0));
        assert_eq!(value["score_discard"], json!(0.0));
    }

    #[test]
    fn missing_native_field_is_an_error_not_a_fabricated_zero() {
        let value = json!({ "enable": true, "trustContacts": true, "trustReplies": true });
        let error = SpamSettings::from_native(&value).unwrap_err();
        assert_eq!(error.code(), "stalwart.unavailable");
        // The operator-facing Display hides the cause; the cause names the missing field.
        let cause = std::error::Error::source(&error)
            .map(ToString::to_string)
            .unwrap_or_default();
        assert!(cause.contains("scoreSpam"), "{cause}");
    }

    #[test]
    fn rule_and_tag_variants_keep_their_native_kind() {
        let rule = SpamRule::from_native(&json!({
            "@type": "Email", "id": "r1", "name": "blocked-sender",
            "description": "A sender", "enable": true, "priority": 100
        }))
        .unwrap();
        assert_eq!(rule.kind, "Email");
        assert_eq!(rule.priority, 100);

        let tag = SpamTag::from_native(&json!({
            "@type": "Score", "id": "t1", "tag": "spam", "score": 3.5
        }))
        .unwrap();
        assert_eq!(tag.kind, "Score");
        assert_eq!(tag.score, Some(3.5));

        let action = SpamTag::from_native(&json!({
            "@type": "Discard", "id": "t2", "tag": "discard"
        }))
        .unwrap();
        assert_eq!(action.score, None);
    }

    #[test]
    fn native_expression_lists_use_numeric_object_keys_not_arrays() {
        let expression = SpamExpression::optional(
            &json!({
                "condition": {"match": {
                    "10": {"if": "true", "then": "'TENTH'"},
                    "2": {"if": "true", "then": "'SECOND'"},
                    "0": {"if": "true", "then": "'FIRST'"}
                }, "else": "false"}
            }),
            "condition",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            expression
                .branches
                .iter()
                .map(|branch| branch.value.as_str())
                .collect::<Vec<_>>(),
            ["'FIRST'", "'SECOND'", "'TENTH'"]
        );
        assert_eq!(expression.otherwise, "false");
    }

    #[test]
    fn native_expressions_preserve_branch_order_and_fallback() {
        let native = json!({
            "@type": "Header", "id": "r1", "name": "example-rule",
            "enable": true, "priority": 12, "description": "Example condition",
            "condition": {
                "match": {
                    "0": {"if": "header == 'one'", "then": "'FIRST'"},
                    "1": {"if": "header == 'two'", "then": "'SECOND'"}
                },
                "else": "'NONE'"
            }
        });
        let rule = SpamRule::from_native(&native).unwrap();
        let expression = rule.condition.unwrap();
        assert_eq!(expression.branches.len(), 2);
        assert_eq!(expression.branches[0].condition, "header == 'one'");
        assert_eq!(expression.branches[1].value, "'SECOND'");
        assert_eq!(expression.otherwise, "'NONE'");
        assert_eq!(rule.description.as_deref(), Some("Example condition"));
        let dnsbl = DnsblServer::from_native(&json!({
            "@type": "Ip", "id": "d1", "name": "example-dnsbl", "enable": true,
            "zone": {"match": {}, "else": "'dnsbl.example.org'"},
            "tag": native["condition"],
        }))
        .unwrap();
        assert_eq!(dnsbl.zone.unwrap().otherwise, "'dnsbl.example.org'");
        assert_eq!(dnsbl.tag.unwrap(), expression);
    }

    #[test]
    fn absent_expression_is_unknown_and_malformed_expression_is_an_error() {
        assert_eq!(
            SpamExpression::optional(&json!({}), "condition").unwrap(),
            None
        );
        assert_eq!(
            SpamExpression::optional(&json!({"condition": null}), "condition").unwrap(),
            None
        );
        for expression in [
            json!("not a native expression"),
            json!({"else": "false"}),
            json!({"match": [], "else": "false"}),
            json!({"match": {}, "else": 42}),
            json!({"match": {"0": {"if": "true"}}, "else": "false"}),
            json!({"match": {"0": {"if": false, "then": "true"}}, "else": "false"}),
            json!({"match": {"-1": {"if": "true", "then": "false"}}, "else": "false"}),
            json!({"match": {"4294967296": {"if": "true", "then": "false"}}, "else": "false"}),
            json!({"match": {"02": {"if": "true", "then": "false"}}, "else": "false"}),
        ] {
            assert!(
                SpamExpression::optional(&json!({"condition": expression}), "condition").is_err()
            );
        }
        let empty = SpamExpression::optional(
            &json!({"condition": {"match": {}, "else": ""}}),
            "condition",
        )
        .unwrap()
        .unwrap();
        assert_eq!(empty.branches.len(), 0);
        assert_eq!(empty.otherwise.len(), 0);
    }

    #[test]
    fn file_extension_content_types_are_read_from_the_native_set() {
        let ext = FileExtension::from_native(&json!({
            "id": "e1", "extension": "exe",
            "contentTypes": { "application/x-msdownload": true },
            "isBad": true, "isArchive": false, "isNz": false
        }))
        .unwrap();
        assert_eq!(ext.content_types, ["application/x-msdownload"]);
        assert!(ext.is_bad);
    }

    #[test]
    fn pyzor_port_out_of_range_is_an_upstream_error() {
        let value = json!({
            "enable": true, "host": "pyzor.example.org", "port": 70000,
            "timeout": 5000, "ratio": 0.2, "allowCount": 10, "blockCount": 5
        });
        assert!(SpamPyzor::from_native(&value).is_err());
    }

    #[test]
    fn reads_are_admin_and_operator_only_writes_are_admin_only() {
        use crate::auth::{Capability, Role};
        assert!(Role::Admin.allows(Capability::ViewSpam));
        assert!(Role::Operator.allows(Capability::ViewSpam));
        assert!(!Role::MailSupport.allows(Capability::ViewSpam));
        assert!(Role::Admin.allows(Capability::ManageSpam));
        assert!(!Role::Operator.allows(Capability::ManageSpam));
        assert!(!Role::MailSupport.allows(Capability::ManageSpam));
    }
}
