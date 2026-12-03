//! Typed native spam mutations. Presence and nullability are independent.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use super::{
    DnsblSettings, PatchField, SpamClassifier, SpamExpression, SpamPyzor, required_bool,
    required_f64, required_str,
};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
pub(crate) enum SpamRuleKind {
    Any,
    Url,
    Domain,
    Email,
    Ip,
    Header,
    Body,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpamRuleCreate {
    pub(crate) kind: SpamRuleKind,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) enable: bool,
    pub(crate) priority: i64,
    pub(crate) condition: SpamExpression,
}

impl SpamRuleCreate {
    pub(crate) fn to_native(&self) -> AppResult<Value> {
        let name = normalized_name(&self.name, true)?;
        description(self.description.as_deref())?;
        bounded_i64(self.priority, -99999, 99999)?;
        Ok(
            json!({"@type": self.kind, "name": name, "description": self.description,
            "enable": self.enable, "priority": self.priority, "condition": self.condition.to_native()?}),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
pub(crate) enum SpamTagKind {
    Score,
    Discard,
    Reject,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpamTagCreate {
    pub(crate) kind: SpamTagKind,
    pub(crate) tag: String,
    pub(crate) score: Option<f64>,
}

impl SpamTagCreate {
    pub(crate) fn to_native(&self) -> AppResult<Value> {
        let mut value = json!({"@type": self.kind, "tag": normalized_name(&self.tag, true)?});
        match (self.kind, self.score) {
            (SpamTagKind::Score, score) => {
                let score = score.unwrap_or(0.0);
                bounded_f64(score, -999_999.0, 999_999.0)?;
                value["score"] = json!(score);
            }
            (_, None) => (),
            _ => return Err(invalid("only Score tags accept score")),
        }
        Ok(value)
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpamTagPatch {
    #[serde(default)]
    #[schema(value_type = Option<SpamTagKind>, nullable = false)]
    pub(crate) kind: PatchField<SpamTagKind>,
    #[serde(default)]
    #[schema(value_type = Option<String>, nullable = false)]
    pub(crate) tag: PatchField<String>,
    #[serde(default)]
    #[schema(value_type = Option<f64>, nullable = false)]
    pub(crate) score: PatchField<f64>,
}

impl SpamTagPatch {
    pub(crate) fn to_native_update(&self, current: &Value) -> AppResult<Value> {
        let current_kind: SpamTagKind = serde_json::from_value(current["@type"].clone())
            .map_err(|_| AppError::upstream("Native tag has an invalid variant"))?;
        let kind = match self.kind {
            PatchField::Set(kind) => kind,
            PatchField::Missing => current_kind,
        };
        let mut update = serde_json::Map::new();
        if let PatchField::Set(tag) = &self.tag {
            update.insert("tag".into(), json!(normalized_name(tag, true)?));
        }
        if let PatchField::Set(score) = self.score {
            if kind != SpamTagKind::Score {
                return Err(invalid("only Score tags accept score"));
            }
            bounded_f64(score, -999_999.0, 999_999.0)?;
            update.insert("score".into(), json!(score));
        }
        if let PatchField::Set(kind) = self.kind {
            update.insert("@type".into(), json!(kind));
            if kind != current_kind {
                // Native variant replacement resets the object. Carry only the shared tag;
                // an omitted Score value is the native default, not a cached prior score.
                if !update.contains_key("tag") {
                    update.insert("tag".into(), json!(required_str(current, "tag")?));
                }
                if kind == SpamTagKind::Score && !update.contains_key("score") {
                    update.insert("score".into(), json!(0.0));
                }
            }
        }
        finish(update)
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DnsblServerCreate {
    pub(crate) kind: SpamRuleKind,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) enable: bool,
    pub(crate) zone: SpamExpression,
    pub(crate) tag: SpamExpression,
}

impl DnsblServerCreate {
    pub(crate) fn to_native(&self) -> AppResult<Value> {
        description(self.description.as_deref())?;
        Ok(
            json!({"@type": self.kind, "name": normalized_name(&self.name, true)?,
            "description": self.description, "enable": self.enable,
            "zone": self.zone.to_native()?, "tag": self.tag.to_native()?}),
        )
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DnsblServerPatch {
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub(crate) description: PatchField<Option<String>>,
    #[serde(default)]
    #[schema(value_type = Option<bool>, nullable = false)]
    pub(crate) enable: PatchField<bool>,
    #[serde(default)]
    #[schema(value_type = Option<SpamExpression>, nullable = false)]
    pub(crate) zone: PatchField<SpamExpression>,
    #[serde(default)]
    #[schema(value_type = Option<SpamExpression>, nullable = false)]
    pub(crate) tag: PatchField<SpamExpression>,
}

impl DnsblServerPatch {
    pub(crate) fn to_native_update(&self) -> AppResult<Value> {
        let mut update = serde_json::Map::new();
        if let PatchField::Set(value) = &self.description {
            description(value.as_deref())?;
            update.insert("description".into(), json!(value));
        }
        insert(&mut update, "enable", &self.enable)?;
        for (key, field) in [("zone", &self.zone), ("tag", &self.tag)] {
            if let PatchField::Set(value) = field {
                update.insert(key.into(), value.to_native()?);
            }
        }
        finish(update)
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileExtensionCreate {
    pub(crate) extension: String,
    pub(crate) content_types: Vec<String>,
    pub(crate) is_bad: bool,
    pub(crate) is_archive: bool,
    pub(crate) is_nz: bool,
}

impl FileExtensionCreate {
    pub(crate) fn to_native(&self) -> AppResult<Value> {
        Ok(
            json!({"extension": normalized_name(&self.extension, false)?,
            "contentTypes": mime_set(&self.content_types)?, "isBad": self.is_bad,
            "isArchive": self.is_archive, "isNz": self.is_nz}),
        )
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileExtensionPatch {
    #[serde(default)]
    #[schema(value_type = Option<Vec<String>>, nullable = false)]
    pub(crate) content_types: PatchField<Vec<String>>,
    #[serde(default)]
    #[schema(value_type = Option<bool>, nullable = false)]
    pub(crate) is_bad: PatchField<bool>,
    #[serde(default)]
    #[schema(value_type = Option<bool>, nullable = false)]
    pub(crate) is_archive: PatchField<bool>,
    #[serde(default)]
    #[schema(value_type = Option<bool>, nullable = false)]
    pub(crate) is_nz: PatchField<bool>,
}

impl FileExtensionPatch {
    pub(crate) fn to_native_update(&self) -> AppResult<Value> {
        let mut update = serde_json::Map::new();
        if let PatchField::Set(types) = &self.content_types {
            update.insert("contentTypes".into(), mime_set(types)?);
        }
        insert(&mut update, "isBad", &self.is_bad)?;
        insert(&mut update, "isArchive", &self.is_archive)?;
        insert(&mut update, "isNz", &self.is_nz)?;
        finish(update)
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DnsblSettingsPatch {
    #[serde(default)]
    #[schema(value_type = Option<u64>, minimum = 1, nullable = false)]
    pub(crate) ip: PatchField<u64>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, minimum = 1, nullable = false)]
    pub(crate) domain: PatchField<u64>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, minimum = 1, nullable = false)]
    pub(crate) email: PatchField<u64>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, minimum = 1, nullable = false)]
    pub(crate) url: PatchField<u64>,
}

impl DnsblSettingsPatch {
    pub(crate) fn to_native_update(&self) -> AppResult<Value> {
        let mut update = serde_json::Map::new();
        for (key, field) in [
            ("ipLimit", &self.ip),
            ("domainLimit", &self.domain),
            ("emailLimit", &self.email),
            ("urlLimit", &self.url),
        ] {
            bounded_field(&mut update, key, field, 1, u64::MAX)?;
        }
        finish(update)
    }
}

impl DnsblSettings {
    pub(crate) fn native_defaults() -> Self {
        Self {
            ip: 50,
            domain: 50,
            email: 50,
            url: 50,
        }
    }
}

/// Native feature count is an enum, not an arbitrary exponent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub(crate) enum ModelSize {
    #[serde(rename = "16")]
    N16,
    #[serde(rename = "17")]
    N17,
    #[serde(rename = "18")]
    N18,
    #[serde(rename = "19")]
    N19,
    #[serde(rename = "20")]
    N20,
    #[serde(rename = "21")]
    N21,
    #[serde(rename = "22")]
    N22,
    #[serde(rename = "23")]
    N23,
    #[serde(rename = "24")]
    N24,
    #[serde(rename = "25")]
    N25,
    #[serde(rename = "26")]
    N26,
    #[serde(rename = "27")]
    N27,
    #[serde(rename = "28")]
    N28,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FtrlParameters {
    pub(crate) alpha: f64,
    pub(crate) beta: f64,
    pub(crate) l1_ratio: f64,
    pub(crate) l2_ratio: f64,
    pub(crate) num_features: ModelSize,
}

impl FtrlParameters {
    fn to_native(&self) -> AppResult<Value> {
        for value in [self.alpha, self.beta, self.l1_ratio, self.l2_ratio] {
            bounded_f64(value, 0.0, f64::MAX)?;
        }
        Ok(
            json!({"alpha": self.alpha, "beta": self.beta, "l1Ratio": self.l1_ratio,
            "l2Ratio": self.l2_ratio, "numFeatures": self.num_features}),
        )
    }

    fn from_native(value: &Value) -> AppResult<Self> {
        Ok(Self {
            alpha: required_f64(value, "alpha")?,
            beta: required_f64(value, "beta")?,
            l1_ratio: required_f64(value, "l1Ratio")?,
            l2_ratio: required_f64(value, "l2Ratio")?,
            num_features: serde_json::from_value(value["numFeatures"].clone())
                .map_err(|_| AppError::upstream("Native classifier size is invalid"))?,
        })
    }

    fn native_defaults(size: ModelSize) -> Self {
        Self {
            alpha: 2.0,
            beta: 1.0,
            l1_ratio: 0.001,
            l2_ratio: 0.0001,
            num_features: size,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", deny_unknown_fields)]
pub(crate) enum SpamClassifierModel {
    Disabled,
    FtrlFh {
        parameters: FtrlParameters,
        feature_l2_normalize: bool,
        feature_log_scale: bool,
    },
    FtrlCcfh {
        parameters: FtrlParameters,
        indicator_parameters: FtrlParameters,
        feature_l2_normalize: bool,
        feature_log_scale: bool,
    },
}

impl SpamClassifierModel {
    pub(crate) fn to_native(&self) -> AppResult<Value> {
        match self {
            Self::Disabled => Ok(json!({"@type": "Disabled"})),
            Self::FtrlFh {
                parameters,
                feature_l2_normalize,
                feature_log_scale,
            } => Ok(json!({"@type": "FtrlFh",
                "parameters": parameters.to_native()?, "featureL2Normalize": feature_l2_normalize, "featureLogScale": feature_log_scale})),
            Self::FtrlCcfh {
                parameters,
                indicator_parameters,
                feature_l2_normalize,
                feature_log_scale,
            } => Ok(json!({"@type": "FtrlCcfh",
                "parameters": parameters.to_native()?, "indicatorParameters": indicator_parameters.to_native()?,
                "featureL2Normalize": feature_l2_normalize, "featureLogScale": feature_log_scale})),
        }
    }

    pub(crate) fn from_native(value: &Value) -> AppResult<Self> {
        match value["@type"].as_str() {
            Some("Disabled") => Ok(Self::Disabled),
            Some("FtrlFh") => Ok(Self::FtrlFh {
                parameters: FtrlParameters::from_native(&value["parameters"])?,
                feature_l2_normalize: required_bool(value, "featureL2Normalize")?,
                feature_log_scale: required_bool(value, "featureLogScale")?,
            }),
            Some("FtrlCcfh") => Ok(Self::FtrlCcfh {
                parameters: FtrlParameters::from_native(&value["parameters"])?,
                indicator_parameters: FtrlParameters::from_native(&value["indicatorParameters"])?,
                feature_l2_normalize: required_bool(value, "featureL2Normalize")?,
                feature_log_scale: required_bool(value, "featureLogScale")?,
            }),
            _ => Err(AppError::upstream("Native classifier model is invalid")),
        }
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpamClassifierPatch {
    #[serde(default)]
    #[schema(value_type = Option<SpamClassifierModel>, nullable = false)]
    pub(crate) model: PatchField<SpamClassifierModel>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, nullable = false)]
    pub(crate) hold_samples_for_ms: PatchField<u64>,
    #[serde(default)]
    #[schema(value_type = Option<u64>)]
    pub(crate) train_frequency_ms: PatchField<Option<u64>>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, minimum = 100, maximum = 100_000, nullable = false)]
    pub(crate) reservoir_capacity: PatchField<u64>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, minimum = 1, maximum = 10000, nullable = false)]
    pub(crate) min_ham_samples: PatchField<u64>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, minimum = 1, maximum = 10000, nullable = false)]
    pub(crate) min_spam_samples: PatchField<u64>,
    #[serde(default)]
    #[schema(value_type = Option<bool>, nullable = false)]
    pub(crate) learn_ham_from_card: PatchField<bool>,
    #[serde(default)]
    #[schema(value_type = Option<bool>, nullable = false)]
    pub(crate) learn_ham_from_reply: PatchField<bool>,
    #[serde(default)]
    #[schema(value_type = Option<bool>, nullable = false)]
    pub(crate) learn_spam_from_traps: PatchField<bool>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, maximum = 100, nullable = false)]
    pub(crate) learn_spam_from_rbl_hits: PatchField<u64>,
}

impl SpamClassifierPatch {
    pub(crate) fn to_native_update(&self) -> AppResult<Value> {
        let mut update = serde_json::Map::new();
        if let PatchField::Set(model) = &self.model {
            update.insert("model".into(), model.to_native()?);
        }
        // A u64 millisecond duration is the native Duration's wire contract, including zero.
        insert(&mut update, "holdSamplesFor", &self.hold_samples_for_ms)?;
        insert(&mut update, "trainInterval", &self.train_frequency_ms)?;
        bounded_field(
            &mut update,
            "reservoirCapacity",
            &self.reservoir_capacity,
            100,
            100_000,
        )?;
        bounded_field(
            &mut update,
            "minHamSamples",
            &self.min_ham_samples,
            1,
            10000,
        )?;
        bounded_field(
            &mut update,
            "minSpamSamples",
            &self.min_spam_samples,
            1,
            10000,
        )?;
        bounded_field(
            &mut update,
            "learnSpamFromRblHits",
            &self.learn_spam_from_rbl_hits,
            0,
            100,
        )?;
        insert(&mut update, "learnHamFromCard", &self.learn_ham_from_card)?;
        insert(&mut update, "learnHamFromReply", &self.learn_ham_from_reply)?;
        insert(
            &mut update,
            "learnSpamFromTraps",
            &self.learn_spam_from_traps,
        )?;
        finish(update)
    }
}

impl SpamClassifier {
    pub(crate) fn native_defaults() -> Self {
        Self {
            model: SpamClassifierModel::FtrlFh {
                parameters: FtrlParameters::native_defaults(ModelSize::N20),
                feature_l2_normalize: true,
                feature_log_scale: true,
            },
            hold_samples_for_ms: 15_552_000_000,
            train_frequency_ms: Some(43_200_000),
            reservoir_capacity: 1024,
            min_ham_samples: 100,
            min_spam_samples: 100,
            learn_ham_from_card: true,
            learn_ham_from_reply: true,
            learn_spam_from_traps: true,
            learn_spam_from_rbl_hits: 2,
        }
    }
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpamPyzorPatch {
    #[serde(default)]
    #[schema(value_type = Option<bool>, nullable = false)]
    pub(crate) enable: PatchField<bool>,
    #[serde(default)]
    #[schema(value_type = Option<String>, nullable = false)]
    pub(crate) host: PatchField<String>,
    #[serde(default)]
    #[schema(value_type = Option<u16>, minimum = 100, nullable = false)]
    pub(crate) port: PatchField<u16>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, nullable = false)]
    pub(crate) timeout_ms: PatchField<u64>,
    #[serde(default)]
    #[schema(value_type = Option<f64>, minimum = 0, maximum = 1, nullable = false)]
    pub(crate) ratio: PatchField<f64>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, minimum = 1, maximum = 1000, nullable = false)]
    pub(crate) allow_count: PatchField<u64>,
    #[serde(default)]
    #[schema(value_type = Option<u64>, minimum = 1, maximum = 1000, nullable = false)]
    pub(crate) block_count: PatchField<u64>,
}

impl SpamPyzorPatch {
    pub(crate) fn to_native_update(&self) -> AppResult<Value> {
        let mut update = serde_json::Map::new();
        if let PatchField::Set(host) = &self.host {
            text(host, 255)?;
        }
        if let PatchField::Set(port) = self.port {
            bounded_i64(i64::from(port), 100, 65535)?;
        }
        if let PatchField::Set(ratio) = self.ratio {
            bounded_f64(ratio, 0.0, 1.0)?;
        }
        insert(&mut update, "enable", &self.enable)?;
        insert(&mut update, "host", &self.host)?;
        insert(&mut update, "port", &self.port)?;
        insert(&mut update, "timeout", &self.timeout_ms)?;
        insert(&mut update, "ratio", &self.ratio)?;
        bounded_field(&mut update, "allowCount", &self.allow_count, 1, 1000)?;
        bounded_field(&mut update, "blockCount", &self.block_count, 1, 1000)?;
        finish(update)
    }
}

impl SpamPyzor {
    pub(crate) fn native_defaults() -> Self {
        Self {
            enable: true,
            host: "public.pyzor.org".into(),
            port: 24441,
            timeout_ms: 5000,
            ratio: 0.2,
            allow_count: 10,
            block_count: 5,
        }
    }
}

fn invalid(message: &str) -> AppError {
    AppError::invalid("spam.patch_invalid", message)
}

fn finish(update: serde_json::Map<String, Value>) -> AppResult<Value> {
    if update.is_empty() {
        return Err(AppError::invalid(
            "spam.patch_empty",
            "submit at least one editable property",
        ));
    }
    Ok(Value::Object(update))
}

fn insert<T: Serialize>(
    update: &mut serde_json::Map<String, Value>,
    key: &str,
    field: &PatchField<T>,
) -> AppResult<()> {
    if let PatchField::Set(value) = field {
        update.insert(
            key.into(),
            serde_json::to_value(value).map_err(AppError::internal)?,
        );
    }
    Ok(())
}

fn bounded_i64(value: i64, min: i64, max: i64) -> AppResult<()> {
    if !(min..=max).contains(&value) {
        return Err(invalid("integer is outside the native range"));
    }
    Ok(())
}

fn bounded_f64(value: f64, min: f64, max: f64) -> AppResult<()> {
    if !value.is_finite() || !(min..=max).contains(&value) {
        return Err(invalid("number must be finite and within the native range"));
    }
    Ok(())
}

fn bounded_field(
    update: &mut serde_json::Map<String, Value>,
    key: &str,
    field: &PatchField<u64>,
    min: u64,
    max: u64,
) -> AppResult<()> {
    if let PatchField::Set(value) = field
        && !(min..=max).contains(value)
    {
        return Err(invalid("integer is outside the native range"));
    }
    insert(update, key, field)
}

fn description(value: Option<&str>) -> AppResult<()> {
    if let Some(value) = value {
        text(value, 8192)?;
    }
    Ok(())
}

fn text(value: &str, max: usize) -> AppResult<()> {
    if value.is_empty() || value.len() > max || value.contains('\0') {
        return Err(invalid("text must be nonempty, bounded and contain no NUL"));
    }
    Ok(())
}

fn normalized_name(value: &str, uppercase: bool) -> AppResult<String> {
    text(value, 255)?;
    let value: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    text(&value, 255)?;
    Ok(if uppercase {
        value.to_uppercase()
    } else {
        value.to_lowercase()
    })
}

fn mime_set(types: &[String]) -> AppResult<Value> {
    if types.len() > 128 {
        return Err(invalid("submit at most 128 MIME types"));
    }
    let mut set = serde_json::Map::new();
    for value in types {
        let value = value.trim();
        text(value, 255)?;
        let valid = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-*".contains(&b))
        };
        if value
            .split_once('/')
            .is_none_or(|(major, minor)| !valid(major) || !valid(minor))
        {
            return Err(invalid("use MIME type/subtype tokens"));
        }
        set.insert(value.to_owned(), json!(true));
    }
    Ok(Value::Object(set))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spam::SpamExpressionBranch;

    #[test]
    fn collection_inputs_are_typed_and_normalize_only_native_properties() {
        let rule: SpamRuleCreate =
            serde_json::from_value(json!({"kind": "Header", "name": " my rule ",
            "description": null, "enable": true, "priority": 500,
            "condition": {"branches": [{"condition": "true", "value": "'ONE'"},
                {"condition": "false", "value": "'TWO'"}], "otherwise": "'OTHER'"}}))
            .unwrap();
        let native = rule.to_native().unwrap();
        assert_eq!(native["name"], "MYRULE");
        assert_eq!(native["condition"]["match"]["1"]["then"], "'TWO'");
        let server: DnsblServerCreate = serde_json::from_value(json!({"kind": "Ip", "name": " test ",
            "description": "Example", "enable": false, "zone": {"branches": [], "otherwise": "'example.org'"},
            "tag": {"branches": [], "otherwise": "'LISTED'"}})).unwrap();
        assert_eq!(server.to_native().unwrap()["name"], "TEST");
        let extension: FileExtensionCreate = serde_json::from_value(json!({"extension": " ZIP ",
            "content_types": [" application/zip ", "application/zip"], "is_bad": false, "is_archive": true, "is_nz": false})).unwrap();
        assert_eq!(
            extension.to_native().unwrap(),
            json!({"extension": "zip", "contentTypes": {"application/zip": true},
            "isBad": false, "isArchive": true, "isNz": false})
        );
        assert!(serde_json::from_value::<SpamRuleCreate>(json!({"kind": "Unknown"})).is_err());
    }

    #[test]
    fn dirty_patches_preserve_omission_and_only_nullable_properties_accept_null() {
        let dns: DnsblServerPatch = serde_json::from_value(json!({"description": null})).unwrap();
        assert_eq!(
            dns.to_native_update().unwrap(),
            json!({"description": null})
        );
        let classifier: SpamClassifierPatch =
            serde_json::from_value(json!({"train_frequency_ms": null})).unwrap();
        assert_eq!(
            classifier.to_native_update().unwrap(),
            json!({"trainInterval": null})
        );
        let file: FileExtensionPatch =
            serde_json::from_value(json!({"content_types": []})).unwrap();
        assert_eq!(
            file.to_native_update().unwrap(),
            json!({"contentTypes": {}})
        );
        for value in [
            json!({"name": "immutable"}),
            json!({"kind": "Ip"}),
            json!({"zone": null}),
            json!({"enable": null}),
        ] {
            assert!(serde_json::from_value::<DnsblServerPatch>(value).is_err());
        }
        for value in [
            json!({"extension": "immutable"}),
            json!({"content_types": null}),
            json!({"is_bad": null}),
        ] {
            assert!(serde_json::from_value::<FileExtensionPatch>(value).is_err());
        }
        for value in [
            json!({"model": null}),
            json!({"hold_samples_for_ms": null}),
            json!({"unknown": 1}),
        ] {
            assert!(serde_json::from_value::<SpamClassifierPatch>(value).is_err());
        }
        assert!(serde_json::from_value::<SpamPyzorPatch>(json!({"ratio": null})).is_err());
        assert!(serde_json::from_value::<DnsblSettingsPatch>(json!({"ip": null})).is_err());
        assert!(serde_json::from_value::<SpamTagPatch>(json!({"score": null})).is_err());
    }

    #[test]
    fn tag_variant_transition_carries_name_and_uses_native_score_default() {
        let current = json!({"@type": "Discard", "tag": "EXAMPLE", "unrelated": true});
        let patch: SpamTagPatch = serde_json::from_value(json!({"kind": "Score"})).unwrap();
        assert_eq!(
            patch.to_native_update(&current).unwrap(),
            json!({"@type": "Score", "tag": "EXAMPLE", "score": 0.0})
        );
        let patch: SpamTagPatch = serde_json::from_value(json!({"score": 1.0})).unwrap();
        assert!(patch.to_native_update(&current).is_err());
        let patch: SpamTagPatch = serde_json::from_value(json!({"tag": " my tag "})).unwrap();
        assert_eq!(
            patch.to_native_update(&current).unwrap(),
            json!({"tag": "MYTAG"})
        );
        let create: SpamTagCreate =
            serde_json::from_value(json!({"kind": "Reject", "tag": "EXAMPLE", "score": 1}))
                .unwrap();
        assert!(create.to_native().is_err());
    }

    #[test]
    fn singleton_bounds_and_empty_patches_fail_at_the_boundary() {
        for body in [json!({}), json!({"ip": 0})] {
            let patch: DnsblSettingsPatch = serde_json::from_value(body).unwrap();
            assert!(patch.to_native_update().is_err());
        }
        for body in [
            json!({}),
            json!({"reservoir_capacity": 99}),
            json!({"reservoir_capacity": 100_001}),
            json!({"min_ham_samples": 0}),
            json!({"min_spam_samples": 10001}),
            json!({"learn_spam_from_rbl_hits": 101}),
        ] {
            let patch: SpamClassifierPatch = serde_json::from_value(body).unwrap();
            assert!(patch.to_native_update().is_err());
        }
        for body in [
            json!({}),
            json!({"host": ""}),
            json!({"port": 99}),
            json!({"ratio": 1.1}),
            json!({"allow_count": 0}),
            json!({"block_count": 1001}),
        ] {
            let patch: SpamPyzorPatch = serde_json::from_value(body).unwrap();
            assert!(patch.to_native_update().is_err());
        }
        let patch: SpamClassifierPatch = serde_json::from_value(json!({"hold_samples_for_ms": 0, "min_ham_samples": 1,
            "min_spam_samples": 10000, "reservoir_capacity": 100_000, "learn_spam_from_rbl_hits": 0})).unwrap();
        assert!(patch.to_native_update().is_ok());
        assert!(bounded_f64(f64::INFINITY, 0.0, f64::MAX).is_err());
        assert!(mime_set(&["not a mime".into()]).is_err());
        assert!(normalized_name(" \t", true).is_err());
    }

    #[test]
    fn classifier_models_round_trip_typed_hyperparameters() {
        for model in [
            SpamClassifierModel::Disabled,
            SpamClassifier::native_defaults().model,
            SpamClassifierModel::FtrlCcfh {
                parameters: FtrlParameters::native_defaults(ModelSize::N20),
                indicator_parameters: FtrlParameters::native_defaults(ModelSize::N18),
                feature_l2_normalize: false,
                feature_log_scale: true,
            },
        ] {
            let wire = model.to_native().unwrap();
            assert_eq!(SpamClassifierModel::from_native(&wire).unwrap(), model);
        }
        let mut parameters = FtrlParameters::native_defaults(ModelSize::N20);
        parameters.alpha = -1.0;
        assert!(parameters.to_native().is_err());
        assert!(serde_json::from_value::<ModelSize>(json!("29")).is_err());
        let settings = SpamClassifier::native_defaults();
        let projection = serde_json::to_value(&settings).unwrap();
        assert_eq!(projection["model"]["kind"], "FtrlFh");
        assert_eq!(projection["train_frequency_ms"], 43_200_000);
    }

    #[test]
    fn expressions_are_bounded_ordered_data_not_panel_evaluation() {
        let mut expression = SpamExpression {
            branches: vec![],
            otherwise: "native_function('anything')".into(),
        };
        assert!(expression.to_native().is_ok());
        expression.otherwise = "x".repeat(8193);
        assert!(expression.to_native().is_err());
        expression.otherwise = "true".into();
        expression.branches = vec![
            SpamExpressionBranch {
                condition: "true".into(),
                value: "'TAG'".into()
            };
            65
        ];
        assert!(expression.to_native().is_err());
        assert!(
            serde_json::from_value::<SpamExpression>(
                json!({"branches": [], "otherwise": "true", "extra": 1})
            )
            .is_err()
        );
    }
}
