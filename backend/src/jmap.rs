//! Bearer-only, personal-account JMAP boundary for the user listener.
//!
//! Wire contract: Stalwart v0.16.24. OAuth scopes do not attenuate native roles;
//! confinement here therefore uses personal primary accounts and a method allowlist.

use std::time::Duration;

use reqwest::header::{AUTHORIZATION, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::config::JmapSettings;
use crate::error::{AppError, AppResult};

pub(crate) const CORE: &str = "urn:ietf:params:jmap:core";
pub(crate) const MAIL: &str = "urn:ietf:params:jmap:mail";
pub(crate) const SUBMISSION: &str = "urn:ietf:params:jmap:submission";
pub(crate) const SIEVE: &str = "urn:ietf:params:jmap:sieve";
pub(crate) const CONTACTS: &str = "urn:ietf:params:jmap:contacts";
pub(crate) const CALENDARS: &str = "urn:ietf:params:jmap:calendars";

const MAX_JSON: usize = 8 * 1024 * 1024;
pub(crate) const MAX_BLOB: usize = 25 * 1024 * 1024;

/// Contains only connection settings, never service credentials.
#[derive(Clone)]
pub(crate) struct JmapTransport {
    http: reqwest::Client,
    base: Url,
}

/// Persisted by authentication; refresh must preserve this complete binding.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct AccountBinding {
    pub(crate) username: String,
    pub(crate) mail: Option<String>,
    pub(crate) contacts: Option<String>,
    pub(crate) calendars: Option<String>,
    pub(crate) sieve: Option<String>,
}

/// Deliberately has no Debug implementation: a bearer header is a secret.
#[derive(Clone)]
pub(crate) struct UserJmap {
    transport: JmapTransport,
    authorization: HeaderValue,
    binding: AccountBinding,
    api: Url,
    download: String,
    upload: String,
    capabilities: Vec<String>,
}

impl JmapTransport {
    pub(crate) fn new(settings: &JmapSettings) -> std::io::Result<Self> {
        validate_base(&settings.base_url).map_err(std::io::Error::other)?;
        if settings.base_url.scheme() != "https" {
            return Err(std::io::Error::other("personal JMAP requires HTTPS"));
        }
        Self::build(settings)
    }

    #[cfg(test)]
    pub(crate) fn for_test_http(settings: &JmapSettings) -> std::io::Result<Self> {
        validate_base(&settings.base_url).map_err(std::io::Error::other)?;
        let loopback = match settings.base_url.host() {
            Some(url::Host::Ipv4(address)) => address.is_loopback(),
            Some(url::Host::Ipv6(address)) => address.is_loopback(),
            _ => false,
        };
        if settings.base_url.scheme() != "http"
            || !loopback
            || settings
                .connect_to
                .is_some_and(|address| !address.ip().is_loopback())
        {
            return Err(std::io::Error::other("test JMAP requires loopback HTTP"));
        }
        Self::build(settings)
    }

    fn build(settings: &JmapSettings) -> std::io::Result<Self> {
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("starmin/", env!("CARGO_PKG_VERSION")));
        if let (Some(address), Some(host)) = (settings.connect_to, settings.base_url.host_str()) {
            builder = builder.resolve(host, address);
        }
        Ok(Self {
            http: builder.build().map_err(std::io::Error::other)?,
            base: settings.base_url.clone(),
        })
    }

    pub(crate) async fn bind(&self, access_token: &str) -> AppResult<UserJmap> {
        let mut authorization = HeaderValue::from_str(&format!("Bearer {access_token}"))
            .map_err(|_| AppError::Unauthorized)?;
        authorization.set_sensitive(true);
        let response = self
            .http
            .get(
                self.base
                    .join("/jmap/session")
                    .map_err(AppError::upstream)?,
            )
            .header(AUTHORIZATION, authorization.clone())
            .send()
            .await
            .map_err(|_| AppError::upstream("JMAP session request failed"))?;
        let session = read_json(response).await?;
        let binding = personal_binding(&session)?;
        let template = |key: &str| -> AppResult<String> {
            let value = session[key]
                .as_str()
                .ok_or_else(|| AppError::upstream("JMAP session URL is missing"))?;
            checked_url(
                &self.base,
                &expand_template(value, "account", "blob", "file", "text/plain"),
            )?;
            Ok(value.to_owned())
        };
        let api = checked_url(
            &self.base,
            session["apiUrl"]
                .as_str()
                .ok_or_else(|| AppError::upstream("JMAP apiUrl is missing"))?,
        )?;
        let download = template("downloadUrl")?;
        let upload = template("uploadUrl")?;
        let capabilities = session["capabilities"]
            .as_object()
            .ok_or_else(|| AppError::upstream("JMAP capabilities are missing"))?
            .keys()
            .cloned()
            .collect();
        Ok(UserJmap {
            transport: self.clone(),
            authorization,
            binding,
            api,
            download,
            upload,
            capabilities,
        })
    }
}

/// The two native DAV namespaces this client speaks. Each is confined to the
/// bound user's own namespace; no route can name another account or home.
#[derive(Clone, Copy)]
pub(crate) enum DavNamespace {
    Card,
    Calendar,
}

impl DavNamespace {
    fn capability(self) -> &'static str {
        match self {
            Self::Card => CONTACTS,
            Self::Calendar => CALENDARS,
        }
    }

    /// Namespace root and the user's own home/principal prefixes.
    fn paths(self, username: &str) -> (String, String, String) {
        let segment = dav_segment(username);
        match self {
            Self::Card => (
                "/dav/card/".to_owned(),
                format!("/dav/card/{segment}/"),
                format!("/dav/pal/{segment}/"),
            ),
            Self::Calendar => (
                "/dav/cal/".to_owned(),
                format!("/dav/cal/{segment}/"),
                format!("/dav/pal/{segment}/"),
            ),
        }
    }
}

impl UserJmap {
    /// DAV is confined to the configured origin and the bound user's native namespace.
    pub(crate) async fn dav_method(
        &self,
        namespace: DavNamespace,
        method: &str,
        path: &str,
        depth: &str,
        body: String,
    ) -> AppResult<Vec<u8>> {
        self.account(namespace.capability())?;
        let (root, home, principal) = namespace.paths(&self.binding.username);
        if !matches!((method, depth), ("PROPFIND", "0" | "1") | ("REPORT", "1"))
            || !safe_dav_path(path)
            || !(path == root || path == principal || path.starts_with(&home))
        {
            return Err(AppError::Forbidden);
        }
        let url = checked_url(&self.transport.base, path)?;
        if url.path() != path || url.query().is_some() {
            return Err(AppError::Forbidden);
        }
        let response = self
            .transport
            .http
            .request(
                reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| AppError::Forbidden)?,
                url,
            )
            .header(AUTHORIZATION, self.authorization.clone())
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/xml; charset=utf-8",
            )
            .header("depth", depth)
            .body(body)
            .send()
            .await
            .map_err(|_| AppError::upstream("DAV request failed"))?;
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(AppError::TooManyRequests);
        }
        if response.status().is_success() && response.status() != reqwest::StatusCode::MULTI_STATUS
        {
            return Err(AppError::upstream("DAV response is not a multistatus"));
        }
        bounded_body(response, MAX_JSON).await
    }

    /// Fetch one confined DAV resource as raw bytes, asserting its exact media
    /// type. Used by the calendar export to return the native iCalendar stream
    /// unchanged, without an XML envelope or CDATA normalization.
    pub(crate) async fn dav_get(
        &self,
        namespace: DavNamespace,
        path: &str,
        content_type: &str,
    ) -> AppResult<Vec<u8>> {
        self.account(namespace.capability())?;
        let (_root, home, _principal) = namespace.paths(&self.binding.username);
        if !safe_dav_path(path) || path.ends_with('/') || !path.starts_with(&home) {
            return Err(AppError::Forbidden);
        }
        let url = checked_url(&self.transport.base, path)?;
        if url.path() != path || url.query().is_some() {
            return Err(AppError::Forbidden);
        }
        let response = self
            .transport
            .http
            .get(url)
            .header(AUTHORIZATION, self.authorization.clone())
            .send()
            .await
            .map_err(|_| AppError::upstream("DAV request failed"))?;
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(AppError::TooManyRequests);
        }
        let media_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| {
                value
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase()
            });
        if media_type.as_deref() != Some(content_type) {
            return Err(AppError::upstream("DAV resource content type mismatch"));
        }
        bounded_body(response, MAX_BLOB).await
    }

    pub(crate) fn account_binding(&self) -> &AccountBinding {
        &self.binding
    }

    pub(crate) fn account(&self, capability: &str) -> AppResult<&str> {
        if !self.capabilities.iter().any(|value| value == capability) {
            return Err(AppError::Forbidden);
        }
        let account = match capability {
            MAIL | SUBMISSION => &self.binding.mail,
            CONTACTS => &self.binding.contacts,
            CALENDARS => &self.binding.calendars,
            SIEVE => &self.binding.sieve,
            _ => return Err(AppError::Forbidden),
        };
        account.as_deref().ok_or(AppError::Forbidden)
    }

    /// Domain handlers supply validated object fields, never a browser JMAP tuple.
    pub(crate) async fn call(
        &self,
        capability: &str,
        method: &str,
        mut args: Value,
    ) -> AppResult<Value> {
        if !allowed_method(capability, method) {
            return Err(AppError::Forbidden);
        }
        let account = self.account(capability)?;
        let object = args.as_object_mut().ok_or_else(|| {
            AppError::invalid("jmap.invalid_arguments", "JMAP arguments must be an object")
        })?;
        // Secondary-account selectors and result references would bypass confinement.
        if object
            .keys()
            .any(|key| key.contains("accountId") || key.starts_with('#'))
        {
            return Err(AppError::Forbidden);
        }
        object.insert("accountId".into(), json!(account));
        let mut using = vec![CORE, capability];
        if capability == SUBMISSION {
            using.push(MAIL);
        }
        let response = self
            .transport
            .http
            .post(self.api.clone())
            .header(AUTHORIZATION, self.authorization.clone())
            .json(&json!({"using": using, "methodCalls": [[method, args, "0"]]}))
            .send()
            .await
            // No automatic retry: a dispatched mutation may already have succeeded.
            .map_err(|_| AppError::upstream("JMAP request outcome is unknown"))?;
        let body = read_json(response).await?;
        let responses = body["methodResponses"]
            .as_array()
            .filter(|items| items.len() == 1)
            .ok_or_else(|| AppError::upstream("unexpected JMAP response count"))?;
        let tuple = responses[0]
            .as_array()
            .filter(|tuple| tuple.len() == 3 && tuple[2] == "0")
            .ok_or_else(|| AppError::upstream("unexpected JMAP response shape"))?;
        if tuple[0] == "error" {
            return Err(crate::stalwart::method_error(&tuple[1]));
        }
        if tuple[0] != method || tuple[1]["accountId"] != account {
            return Err(AppError::upstream(
                "JMAP response account or method mismatch",
            ));
        }
        Ok(tuple[1].clone())
    }

    pub(crate) async fn upload(
        &self,
        capability: &str,
        bytes: Vec<u8>,
        content_type: &str,
    ) -> AppResult<Value> {
        if bytes.len() > MAX_BLOB {
            return Err(AppError::invalid(
                "mail.attachment_too_large",
                "Upload exceeds 25 MiB",
            ));
        }
        let account = self.account(capability)?;
        let url = checked_url(
            &self.transport.base,
            &expand_template(&self.upload, account, "", "", content_type),
        )?;
        let response = self
            .transport
            .http
            .post(url)
            .header(AUTHORIZATION, self.authorization.clone())
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(bytes)
            .send()
            .await
            .map_err(|_| AppError::upstream("JMAP upload request failed"))?;
        let result = read_json(response).await?;
        if result["accountId"] != account || result["blobId"].as_str().is_none() {
            return Err(AppError::upstream("JMAP upload account or blob mismatch"));
        }
        Ok(result)
    }

    /// The caller must first resolve the blob through an owned message or resource.
    pub(crate) async fn download(
        &self,
        capability: &str,
        blob_id: &str,
        name: &str,
        content_type: &str,
        maximum: usize,
    ) -> AppResult<Vec<u8>> {
        let account = self.account(capability)?;
        let url = checked_url(
            &self.transport.base,
            &expand_template(&self.download, account, blob_id, name, content_type),
        )?;
        let response = self
            .transport
            .http
            .get(url)
            .header(AUTHORIZATION, self.authorization.clone())
            .send()
            .await
            .map_err(|_| AppError::upstream("JMAP download request failed"))?;
        bounded_body(response, maximum.min(MAX_BLOB)).await
    }
}

pub(super) fn dav_segment(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC)
        .to_string()
        .replace("%2D", "-")
        .replace("%2E", ".")
        .replace("%5F", "_")
        .replace("%7E", "~")
}

pub(super) fn safe_dav_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.contains("//")
        && !path.contains(['?', '#', '\\'])
        && path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .all(|segment| {
                let Ok(decoded) = percent_encoding::percent_decode_str(segment).decode_utf8()
                else {
                    return false;
                };
                !matches!(decoded.as_ref(), "." | "..")
                    && !decoded.contains(['/', '\\', '%'])
                    && !decoded.chars().any(char::is_control)
            })
}

fn personal_binding(session: &Value) -> AppResult<AccountBinding> {
    let username = session["username"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or(AppError::Unauthorized)?;
    let primary = |capability: &str| -> AppResult<Option<String>> {
        let Some(id) = session["primaryAccounts"][capability].as_str() else {
            return Ok(None);
        };
        let account = &session["accounts"][id];
        if account["isPersonal"] != true || !account["accountCapabilities"][capability].is_object()
        {
            return Err(AppError::Forbidden);
        }
        Ok(Some(id.to_owned()))
    };
    let binding = AccountBinding {
        username: username.to_owned(),
        mail: primary(MAIL)?,
        contacts: primary(CONTACTS)?,
        calendars: primary(CALENDARS)?,
        sieve: primary(SIEVE)?,
    };
    if binding.mail.is_none() {
        return Err(AppError::Forbidden);
    }
    if let Some(submission) = session["primaryAccounts"][SUBMISSION].as_str()
        && (binding.mail.as_deref() != Some(submission)
            || !session["accounts"][submission]["accountCapabilities"][SUBMISSION].is_object())
    {
        return Err(AppError::Forbidden);
    }
    Ok(binding)
}

fn allowed_method(capability: &str, method: &str) -> bool {
    match capability {
        MAIL => matches!(
            method,
            "Mailbox/get"
                | "Mailbox/query"
                | "Mailbox/set"
                | "Mailbox/changes"
                | "Email/get"
                | "Email/query"
                | "Email/set"
                | "Email/changes"
                | "Email/queryChanges"
                | "Email/import"
                | "Email/copy"
                | "Thread/get"
        ),
        SUBMISSION => matches!(
            method,
            "Identity/get"
                | "Identity/set"
                | "EmailSubmission/get"
                | "EmailSubmission/query"
                | "EmailSubmission/set"
        ),
        CONTACTS => matches!(
            method,
            "AddressBook/get"
                | "AddressBook/set"
                | "AddressBook/changes"
                | "ContactCard/get"
                | "ContactCard/query"
                | "ContactCard/set"
                | "ContactCard/changes"
                | "ContactCard/parse"
        ),
        CALENDARS => matches!(
            method,
            "Calendar/get"
                | "Calendar/set"
                | "Calendar/changes"
                | "CalendarEvent/get"
                | "CalendarEvent/query"
                | "CalendarEvent/set"
                | "CalendarEvent/changes"
                | "CalendarEvent/parse"
                | "ParticipantIdentity/get"
        ),
        SIEVE => matches!(
            method,
            "SieveScript/get" | "SieveScript/set" | "SieveScript/validate"
        ),
        _ => false,
    }
}

fn validate_base(url: &Url) -> AppResult<()> {
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::invalid(
            "jmap.invalid_url",
            "JMAP URL must be an http(s) origin without credentials",
        ));
    }
    Ok(())
}

fn checked_url(base: &Url, value: &str) -> AppResult<Url> {
    let url = base
        .join(value)
        .map_err(|_| AppError::upstream("invalid JMAP URL"))?;
    validate_base(&url)?;
    if url.origin() != base.origin() || value.contains('{') || value.contains('}') {
        return Err(AppError::upstream("JMAP URL leaves the configured origin"));
    }
    Ok(url)
}

fn expand_template(template: &str, account: &str, blob: &str, name: &str, mime: &str) -> String {
    let encode =
        |value: &str| url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>();
    template
        .replace("{accountId}", &encode(account))
        .replace("{blobId}", &encode(blob))
        .replace("{name}", &encode(name))
        .replace("{type}", &encode(mime))
}

async fn read_json(response: reqwest::Response) -> AppResult<Value> {
    serde_json::from_slice(&bounded_body(response, MAX_JSON).await?)
        .map_err(|_| AppError::upstream("invalid JMAP JSON response"))
}

async fn bounded_body(mut response: reqwest::Response, maximum: usize) -> AppResult<Vec<u8>> {
    match response.status() {
        reqwest::StatusCode::UNAUTHORIZED => return Err(AppError::Unauthorized),
        reqwest::StatusCode::FORBIDDEN => return Err(AppError::Forbidden),
        reqwest::StatusCode::NOT_FOUND => return Err(AppError::NotFound("resource")),
        status if !status.is_success() => {
            // Preserve diagnostic categories, never the response body or arbitrary header values.
            let limit = response
                .headers()
                .get("ratelimit-policy")
                .map_or("none", |value| {
                    match value
                        .to_str()
                        .unwrap_or_default()
                        .split(';')
                        .next()
                        .unwrap_or_default()
                        .trim()
                    {
                        "\"concurrent-requests\"" => "concurrent-requests",
                        "\"concurrent-uploads\"" => "concurrent-uploads",
                        "\"requests\"" => "requests",
                        _ => "other",
                    }
                });
            return Err(AppError::upstream(format!(
                "JMAP HTTP request rejected (status {}, limit {limit})",
                status.as_u16()
            )));
        }
        _ => {}
    }
    if response
        .content_length()
        .is_some_and(|length| length > maximum as u64)
    {
        return Err(AppError::upstream("JMAP response exceeds limit"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| AppError::upstream("JMAP response interrupted"))?
    {
        if bytes.len().saturating_add(chunk.len()) > maximum {
            return Err(AppError::upstream("JMAP response exceeds limit"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dav_paths_reject_normalization_and_escaped_delimiters() {
        for path in [
            "https://example.org/dav/card/person/",
            "//example.org/dav/card/person/",
            "/dav/card/person/../foreign/",
            "/dav/card/person/%2e%2e/",
            "/dav/card/person/%2Fforeign/",
            "/dav/card/person/%5Cforeign/",
            "/dav/card/person/%252Fforeign/",
            "/dav/card/person//book/",
            "/dav/card/person/book/#fragment",
            "/dav/card/person/book/?query",
            "/dav/card/person/%00/",
        ] {
            assert!(!safe_dav_path(path), "must reject unsafe DAV path");
        }
        assert!(safe_dav_path(
            "/dav/card/person%40example.com/book/native.vcf"
        ));
        assert_eq!(dav_segment("person@example.com"), "person%40example.com");
    }

    #[tokio::test]
    async fn dav_response_body_is_bounded_at_eight_mib() {
        let response = axum::http::Response::builder()
            .status(207)
            .header("content-length", MAX_JSON + 1)
            .body(vec![b'x'; MAX_JSON + 1])
            .unwrap();
        assert_eq!(
            bounded_body(reqwest::Response::from(response), MAX_JSON)
                .await
                .unwrap_err()
                .code(),
            "stalwart.unavailable"
        );
    }

    #[tokio::test]
    async fn rejected_http_diagnostics_keep_only_status_and_known_limit_categories() {
        use std::error::Error;

        for (status, header, limit) in [
            (
                429,
                Some("\"concurrent-requests\";q=4"),
                "concurrent-requests",
            ),
            (
                429,
                Some("\"concurrent-uploads\";q=4"),
                "concurrent-uploads",
            ),
            (429, Some("\"requests\";q=1000;w=60"), "requests"),
            (503, Some("private-response-value"), "other"),
            (502, None, "none"),
        ] {
            let mut response = axum::http::Response::builder().status(status);
            if let Some(header) = header {
                response = response.header("ratelimit-policy", header);
            }
            let response = reqwest::Response::from(response.body("private-response-body").unwrap());
            let error = bounded_body(response, MAX_JSON).await.unwrap_err();
            assert_eq!(error.code(), "stalwart.unavailable");
            assert_eq!(
                error.source().unwrap().to_string(),
                format!("JMAP HTTP request rejected (status {status}, limit {limit})")
            );
            assert!(!format!("{error:?}").contains("private-response"));
        }
        for (status, code) in [
            (401, "auth.required"),
            (403, "auth.forbidden"),
            (404, "not_found"),
        ] {
            let response = axum::http::Response::builder()
                .status(status)
                .body("")
                .unwrap();
            assert_eq!(
                bounded_body(reqwest::Response::from(response), MAX_JSON)
                    .await
                    .unwrap_err()
                    .code(),
                code
            );
        }
    }

    #[test]
    fn personal_security_rejects_plain_http_transport() {
        for origin in [
            "http://mail.example.com",
            "http://127.0.0.1",
            "http://[::1]",
        ] {
            let settings = JmapSettings {
                base_url: origin.parse().unwrap(),
                connect_to: None,
            };
            assert!(
                JmapTransport::new(&settings).is_err(),
                "personal bearer transport must reject plaintext HTTP before dispatch"
            );
        }
    }

    #[test]
    fn personal_security_test_transport_is_loopback_only() {
        for origin in ["http://127.0.0.1", "http://[::1]"] {
            let settings = JmapSettings {
                base_url: origin.parse().unwrap(),
                connect_to: None,
            };
            assert!(JmapTransport::for_test_http(&settings).is_ok());
        }
        for origin in [
            "http://mail.example.com",
            "http://192.0.2.1",
            "https://127.0.0.1",
        ] {
            let settings = JmapSettings {
                base_url: origin.parse().unwrap(),
                connect_to: None,
            };
            assert!(JmapTransport::for_test_http(&settings).is_err());
        }
        let settings = JmapSettings {
            base_url: "http://127.0.0.1".parse().unwrap(),
            connect_to: Some("192.0.2.1:80".parse().unwrap()),
        };
        assert!(JmapTransport::for_test_http(&settings).is_err());
        let settings = JmapSettings {
            base_url: "https://mail.example.com".parse().unwrap(),
            connect_to: None,
        };
        assert!(JmapTransport::new(&settings).is_ok());
    }

    #[test]
    fn rejects_management_and_cross_origin_templates() {
        for capability in [MAIL, SUBMISSION, CONTACTS, CALENDARS, SIEVE, CORE] {
            assert!(!allowed_method(capability, "x:Account/get"));
            assert!(!allowed_method(capability, "Blob/copy"));
        }
        let base = Url::parse("https://mail.example.com").unwrap();
        for value in [
            "https://other.example.com/blob",
            "//other.example.com/blob",
            "https://user:secret@mail.example.com/blob",
            "/blob/{unknown}",
            "/blob#fragment",
        ] {
            assert!(checked_url(&base, value).is_err());
        }
        assert!(checked_url(&base, "/jmap/").is_ok());
    }

    #[test]
    fn binds_only_personal_primary_accounts() {
        let mut session = json!({"username":"user@example.com", "primaryAccounts": {MAIL:"a"}, "accounts":{"a":{"isPersonal":true,"accountCapabilities":{MAIL:{}}}}});
        assert_eq!(
            personal_binding(&session).unwrap().mail.as_deref(),
            Some("a")
        );
        session["accounts"]["a"]["isPersonal"] = json!(false);
        assert!(personal_binding(&session).is_err());
        session["primaryAccounts"][MAIL] = json!("foreign");
        assert!(personal_binding(&session).is_err());
    }

    #[test]
    fn substitutions_cannot_change_url_structure() {
        let url = expand_template(
            "/blob/{accountId}/{blobId}/{name}?type={type}",
            "a/b",
            "../foreign",
            "x?y#z",
            "text/plain",
        );
        assert_eq!(url, "/blob/a%2Fb/..%2Fforeign/x%3Fy%23z?type=text%2Fplain");
    }
}
