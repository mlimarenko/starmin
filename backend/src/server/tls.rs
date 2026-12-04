//! Read-only native TLS metadata. Registry objects describe stored certificates and ACME
//! providers; they are not a live handshake or proof that TLS is currently served.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use crate::{
    error::{AppError, AppResult},
    server::operations::native_id,
    stalwart::Stalwart,
};

const CERTIFICATE_OBJECT: &str = "Certificate";
const ACME_OBJECT: &str = "AcmeProvider";
const CERTIFICATE_PROPERTIES: &[&str] = &[
    "issuer",
    "subjectAlternativeNames",
    "notValidBefore",
    "notValidAfter",
];
const ACME_PROPERTIES: &[&str] = &["description", "challengeType", "renewBefore", "reuseKey"];
const MAX_TLS_OBJECTS: usize = 1_000;
const MAX_NAMES: usize = 100;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CertificateView {
    pub(crate) id: String,
    pub(crate) issuer: String,
    pub(crate) subject_alternative_names: Vec<String>,
    pub(crate) not_valid_before: DateTime<Utc>,
    pub(crate) not_valid_after: DateTime<Utc>,
}

impl CertificateView {
    fn from_native(value: &Value) -> AppResult<Self> {
        let invalid = || AppError::upstream("native certificate projection invalid");
        let id = value["id"]
            .as_str()
            .filter(|id| native_id(id))
            .ok_or_else(invalid)?
            .to_owned();
        let issuer = value["issuer"]
            .as_str()
            .filter(|issuer| !issuer.is_empty() && issuer.len() <= 512)
            .ok_or_else(invalid)?
            .to_owned();
        let names = value["subjectAlternativeNames"]
            .as_object()
            .filter(|names| names.len() <= MAX_NAMES)
            .ok_or_else(invalid)?;
        let mut subject_alternative_names = Vec::with_capacity(names.len());
        for (name, enabled) in names {
            if enabled != &Value::Bool(true) || name.is_empty() || name.len() > 255 {
                return Err(invalid());
            }
            subject_alternative_names.push(name.clone());
        }
        subject_alternative_names.sort();
        let not_valid_before = value["notValidBefore"]
            .as_str()
            .ok_or_else(invalid)?
            .parse()
            .map_err(|_| invalid())?;
        let not_valid_after = value["notValidAfter"]
            .as_str()
            .ok_or_else(invalid)?
            .parse()
            .map_err(|_| invalid())?;
        Ok(Self {
            id,
            issuer,
            subject_alternative_names,
            not_valid_before,
            not_valid_after,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub(crate) enum AcmeChallengeType {
    TlsAlpn01,
    DnsPersist01,
    Dns01,
    Http01,
}

impl AcmeChallengeType {
    fn from_native(value: &Value) -> AppResult<Self> {
        match value.as_str() {
            Some("TlsAlpn01") => Ok(Self::TlsAlpn01),
            Some("DnsPersist01") => Ok(Self::DnsPersist01),
            Some("Dns01") => Ok(Self::Dns01),
            Some("Http01") => Ok(Self::Http01),
            _ => Err(AppError::upstream(
                "native ACME challenge type is not supported",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub(crate) enum AcmeRenewBefore {
    R12,
    R23,
    R34,
    R45,
}

impl AcmeRenewBefore {
    fn from_native(value: &Value) -> AppResult<Self> {
        match value.as_str() {
            Some("R12") => Ok(Self::R12),
            Some("R23") => Ok(Self::R23),
            Some("R34") => Ok(Self::R34),
            Some("R45") => Ok(Self::R45),
            _ => Err(AppError::upstream(
                "native ACME renewal setting is not supported",
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AcmeProviderView {
    pub(crate) id: String,
    pub(crate) description: String,
    pub(crate) challenge_type: AcmeChallengeType,
    pub(crate) renew_before: AcmeRenewBefore,
    pub(crate) reuse_key: bool,
}

impl AcmeProviderView {
    fn from_native(value: &Value) -> AppResult<Self> {
        let invalid = || AppError::upstream("native ACME provider projection invalid");
        let id = value["id"]
            .as_str()
            .filter(|id| native_id(id))
            .ok_or_else(invalid)?
            .to_owned();
        let description = value["description"]
            .as_str()
            .filter(|description| description.len() <= 256)
            .ok_or_else(invalid)?
            .to_owned();
        let challenge_type = AcmeChallengeType::from_native(&value["challengeType"])?;
        let renew_before = AcmeRenewBefore::from_native(&value["renewBefore"])?;
        let reuse_key = value["reuseKey"].as_bool().ok_or_else(invalid)?;
        Ok(Self {
            id,
            description,
            challenge_type,
            renew_before,
            reuse_key,
        })
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TlsView {
    pub(crate) certificates: Vec<CertificateView>,
    pub(crate) acme_providers: Vec<AcmeProviderView>,
}

pub(crate) async fn read(stalwart: &Stalwart) -> AppResult<TlsView> {
    let certificates =
        crate::directory::load_all(stalwart, CERTIFICATE_OBJECT, CERTIFICATE_PROPERTIES).await?;
    if certificates.len() > MAX_TLS_OBJECTS {
        return Err(AppError::upstream(
            "native certificate count exceeds the bounded page",
        ));
    }
    let mut certificates = certificates
        .iter()
        .map(CertificateView::from_native)
        .collect::<AppResult<Vec<_>>>()?;
    certificates.sort_by(|left, right| {
        left.not_valid_after
            .cmp(&right.not_valid_after)
            .then_with(|| left.id.cmp(&right.id))
    });

    let acme_providers = crate::directory::load_all(stalwart, ACME_OBJECT, ACME_PROPERTIES).await?;
    if acme_providers.len() > MAX_TLS_OBJECTS {
        return Err(AppError::upstream(
            "native ACME provider count exceeds the bounded page",
        ));
    }
    let mut acme_providers = acme_providers
        .iter()
        .map(AcmeProviderView::from_native)
        .collect::<AppResult<Vec<_>>>()?;
    acme_providers.sort_by(|left, right| {
        left.description
            .to_lowercase()
            .cmp(&right.description.to_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });

    Ok(TlsView {
        certificates,
        acme_providers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn certificate_projection_keeps_identity_and_validity_only() {
        let view = CertificateView::from_native(&json!({
            "id": "b",
            "issuer": "CN=example.org",
            "subjectAlternativeNames": {"mail.example.org": true, "example.org": true},
            "notValidBefore": "2026-01-01T00:00:00Z",
            "notValidAfter": "2027-01-01T00:00:00Z",
            "certificate": {"value": "PRIVATE_CERT"},
            "privateKey": {"secret": "PRIVATE_KEY"}
        }))
        .unwrap();
        assert_eq!(view.issuer, "CN=example.org");
        assert_eq!(
            view.subject_alternative_names,
            vec!["example.org", "mail.example.org"]
        );
        let wire = serde_json::to_string(&view).unwrap();
        assert!(!wire.contains("PRIVATE_CERT"));
        assert!(!wire.contains("PRIVATE_KEY"));
    }

    #[test]
    fn acme_projection_keeps_nonsecret_settings_only() {
        let view = AcmeProviderView::from_native(&json!({
            "id": "b",
            "description": "Example CA",
            "challengeType": "Dns01",
            "renewBefore": "R23",
            "reuseKey": true,
            "directory": "https://acme.example.org/directory",
            "accountUri": "https://acme.example.org/account/1",
            "accountKey": "PRIVATE_ACCOUNT_KEY",
            "contact": {"ops@example.org": true}
        }))
        .unwrap();
        assert_eq!(view.challenge_type, AcmeChallengeType::Dns01);
        assert_eq!(view.renew_before, AcmeRenewBefore::R23);
        let wire = serde_json::to_string(&view).unwrap();
        for secret in ["acme.example.org", "PRIVATE_ACCOUNT_KEY", "ops@example.org"] {
            assert!(!wire.contains(secret));
        }
    }

    #[test]
    fn malformed_certificate_and_acme_metadata_fail_closed() {
        assert!(
            CertificateView::from_native(&json!({
                "id": "b",
                "issuer": "CN=example.org",
                "subjectAlternativeNames": {"example.org": false},
                "notValidBefore": "2026-01-01T00:00:00Z",
                "notValidAfter": "2027-01-01T00:00:00Z"
            }))
            .is_err()
        );
        assert!(
            AcmeProviderView::from_native(&json!({
                "id": "b",
                "description": "Example CA",
                "challengeType": "Unknown",
                "renewBefore": "R23",
                "reuseKey": true
            }))
            .is_err()
        );
    }
}
