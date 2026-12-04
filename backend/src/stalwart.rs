//! Stalwart API client (JMAP).
//!
//! Two modes: management calls (`x:*`, as the panel's service account) and calls on behalf
//! of a mailbox (mail, Sieve), signing in as `<mailbox address>%<service account>` with the
//! service account password — Stalwart's impersonation.

use std::time::Duration;

use base64::Engine as _;
use reqwest::header::{AUTHORIZATION, HeaderValue};
use serde_json::{Value, json};
use url::Url;

use crate::config::{StalwartSettings, read_secret};
use crate::error::{AppError, AppResult, NativeProperty};

pub(crate) const CORE: &str = "urn:ietf:params:jmap:core";
pub(crate) const MANAGEMENT: &str = "urn:stalwart:jmap";
pub(crate) const MAIL: &str = "urn:ietf:params:jmap:mail";
pub(crate) const SIEVE: &str = "urn:ietf:params:jmap:sieve";
/// Native `Id::singleton().as_string()`, using Stalwart's custom (not RFC 4648) alphabet.
pub(crate) const SINGLETON_ID: &str = "singleton";

#[derive(Clone)]
pub(crate) struct Stalwart {
    http: reqwest::Client,
    base: Url,
    username: String,
    password: String,
}

/// On whose behalf a call is made.
#[derive(Debug, Clone, Copy)]
pub(crate) enum As<'a> {
    Service,
    Mailbox(&'a str),
}

/// JMAP session of a mailbox: its account ids and upload/download URL templates.
#[derive(Debug, Clone)]
pub(crate) struct UserSession {
    pub(crate) email: String,
    pub(crate) mail_account: String,
    pub(crate) sieve_account: String,
    download_url: String,
    upload_url: String,
}

impl Stalwart {
    pub(crate) fn new(cfg: &StalwartSettings) -> std::io::Result<Self> {
        let password = read_secret(&cfg.password_file)?;
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("starmin/", env!("CARGO_PKG_VERSION")));
        if let (Some(addr), Some(host)) = (cfg.connect_to, cfg.base_url.host_str()) {
            builder = builder.resolve(host, addr);
        }
        let http = builder.build().map_err(std::io::Error::other)?;
        Ok(Self {
            http,
            base: cfg.base_url.clone(),
            username: cfg.username.clone(),
            password,
        })
    }

    fn auth_header(&self, who: As<'_>) -> HeaderValue {
        let login = match who {
            As::Service => self.username.clone(),
            As::Mailbox(email) => format!("{email}%{}", self.username),
        };
        let token =
            base64::engine::general_purpose::STANDARD.encode(format!("{login}:{}", self.password));
        let mut value = HeaderValue::from_str(&format!("Basic {token}"))
            .expect("base64 is a valid header value");
        value.set_sensitive(true);
        value
    }

    fn url(&self, path: &str) -> Url {
        self.base.join(path).expect("constant relative path")
    }

    fn unauthorized(who: As<'_>) -> AppError {
        match who {
            As::Service => AppError::upstream("Stalwart rejected the service account credentials"),
            As::Mailbox(email) => AppError::conflict(
                "stalwart.impersonation_denied",
                format!("Stalwart refused access on behalf of {email}"),
            ),
        }
    }

    /// Call JMAP methods; returns the method responses in order.
    pub(crate) async fn call(
        &self,
        who: As<'_>,
        capabilities: &[&str],
        calls: Vec<Value>,
    ) -> AppResult<Vec<Value>> {
        self.call_limited(who, capabilities, calls, None).await
    }

    async fn call_limited(
        &self,
        who: As<'_>,
        capabilities: &[&str],
        calls: Vec<Value>,
        byte_limit: Option<usize>,
    ) -> AppResult<Vec<Value>> {
        let mut using = vec![CORE];
        using.extend_from_slice(capabilities);
        let mut response = self
            .http
            .post(self.url("/jmap/"))
            .header(AUTHORIZATION, self.auth_header(who))
            .json(&json!({ "using": using, "methodCalls": calls }))
            .send()
            .await
            .map_err(|_| AppError::upstream("native request failed"))?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(Self::unauthorized(who));
        }
        if !status.is_success() {
            return Err(AppError::upstream("native HTTP request rejected"));
        }
        let body: Value = if let Some(limit) = byte_limit {
            bounded_json(&mut response, limit).await?
        } else {
            response
                .json()
                .await
                .map_err(|_| AppError::upstream("invalid native JSON response"))?
        };
        correlated_responses(&calls, &body)
    }

    /// A single management call (`x:*`).
    pub(crate) async fn manage(&self, method: &str, args: Value) -> AppResult<Value> {
        let mut out = self
            .call(As::Service, &[MANAGEMENT], vec![json!([method, args, "0"])])
            .await?;
        Ok(out.remove(0))
    }

    /// Bounded management reads retain the same transport correlation validation.
    pub(crate) async fn manage_bounded(&self, method: &str, args: Value) -> AppResult<Value> {
        self.manage_bounded_with_limit(method, args, 256 * 1024)
            .await
    }

    /// A bounded read with an explicit ceiling, for projections whose native objects
    /// legitimately exceed the default 256 KiB, such as a DMARC report.
    pub(crate) async fn manage_bounded_with_limit(
        &self,
        method: &str,
        args: Value,
        limit: usize,
    ) -> AppResult<Value> {
        let mut out = self
            .call_limited(
                As::Service,
                &[MANAGEMENT],
                vec![json!([method, args, "0"])],
                Some(limit),
            )
            .await?;
        Ok(out.remove(0))
    }

    /// Read a singleton by its native wire id. Only an explicit `notFound` means unconfigured;
    /// malformed replies must not be presented as a missing configuration.
    pub(crate) async fn manage_singleton(
        &self,
        object: &str,
        properties: &[&str],
    ) -> AppResult<Option<Value>> {
        let result = self
            .manage(
                &format!("x:{object}/get"),
                json!({"ids": [SINGLETON_ID], "properties": properties}),
            )
            .await?;
        let list = result["list"]
            .as_array()
            .ok_or_else(|| AppError::upstream("native singleton response has no list"))?;
        match list.as_slice() {
            [value] if value["id"].as_str() == Some(SINGLETON_ID) => Ok(Some(value.clone())),
            [] if result["notFound"]
                .as_array()
                .is_some_and(|ids| ids.contains(&json!(SINGLETON_ID))) =>
            {
                Ok(None)
            }
            _ => Err(AppError::upstream("unexpected native singleton response")),
        }
    }

    /// `x:<Object>/set`; a rejected create/update/destroy becomes an operator-readable error.
    pub(crate) async fn manage_set(&self, object: &str, args: Value) -> AppResult<Value> {
        self.manage_set_using(object, args, &[MANAGEMENT]).await
    }

    async fn manage_set_using(
        &self,
        object: &str,
        args: Value,
        capabilities: &[&str],
    ) -> AppResult<Value> {
        let mut result = self
            .call(
                As::Service,
                capabilities,
                vec![json!([format!("x:{object}/set"), args.clone(), "0"])],
            )
            .await?;
        let result = result.remove(0);
        check_set(&args, &result)?;
        Ok(result)
    }

    /// JMAP session on behalf of a mailbox.
    pub(crate) async fn user_session(&self, email: &str) -> AppResult<UserSession> {
        let who = As::Mailbox(email);
        let response = self
            .http
            .get(self.url("/jmap/session"))
            .header(AUTHORIZATION, self.auth_header(who))
            .send()
            .await
            .map_err(|_| AppError::upstream("native session request failed"))?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Err(Self::unauthorized(who));
        }
        let s: Value = response
            .error_for_status()
            .map_err(|_| AppError::upstream("native session request rejected"))?
            .json()
            .await
            .map_err(|_| AppError::upstream("invalid native session response"))?;
        let primary = |cap: &str| s["primaryAccounts"][cap].as_str().map(str::to_owned);
        Ok(UserSession {
            email: email.to_owned(),
            mail_account: primary(MAIL)
                .ok_or_else(|| AppError::upstream("session has no mail account"))?,
            sieve_account: primary(SIEVE)
                .ok_or_else(|| AppError::upstream("session has no sieve account"))?,
            download_url: s["downloadUrl"].as_str().unwrap_or_default().to_owned(),
            upload_url: s["uploadUrl"].as_str().unwrap_or_default().to_owned(),
        })
    }

    /// Download a blob of a mailbox (a whole message or an attachment).
    pub(crate) async fn download(
        &self,
        session: &UserSession,
        account: &str,
        blob_id: &str,
        name: &str,
        mime: &str,
    ) -> AppResult<reqwest::Response> {
        let url = session
            .download_url
            .replace("{accountId}", account)
            .replace("{blobId}", blob_id)
            .replace("{type}", &urlencode(mime))
            .replace("{name}", &urlencode(name));
        let response = self
            .http
            .get(url)
            .header(AUTHORIZATION, self.auth_header(As::Mailbox(&session.email)))
            .send()
            .await
            .map_err(|_| AppError::upstream("native download request failed"))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(AppError::NotFound("blob"));
        }
        response
            .error_for_status()
            .map_err(|_| AppError::upstream("native download request rejected"))
    }

    /// Upload a blob to a mailbox (e.g. a Sieve script); returns its blobId.
    pub(crate) async fn upload(
        &self,
        session: &UserSession,
        account: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> AppResult<String> {
        let url = session.upload_url.replace("{accountId}", account);
        let r: Value = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.auth_header(As::Mailbox(&session.email)))
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(body)
            .send()
            .await
            .map_err(|_| AppError::upstream("native upload request failed"))?
            .error_for_status()
            .map_err(|_| AppError::upstream("native upload request rejected"))?
            .json()
            .await
            .map_err(|_| AppError::upstream("invalid native upload response"))?;
        r["blobId"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| AppError::upstream("upload response has no blobId"))
    }
}

#[cfg(test)]
impl Stalwart {
    /// A client aimed at an in-process synthetic JMAP server; no real credentials or network.
    pub(crate) fn for_test(base: Url) -> Self {
        Self {
            http: reqwest::Client::new(),
            base,
            username: "service".into(),
            password: "test".into(),
        }
    }
}

async fn bounded_json(response: &mut reqwest::Response, limit: usize) -> AppResult<Value> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(AppError::upstream("native response exceeds safe bounds"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| AppError::upstream("native response failed"))?
    {
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(AppError::upstream("native response exceeds safe bounds"));
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| AppError::upstream("invalid native JSON response"))
}

/// Require every requested write to succeed for consumers without per-item result reporting.
pub(crate) fn check_set(request: &Value, result: &Value) -> AppResult<()> {
    for key in ["notCreated", "notUpdated", "notDestroyed"] {
        if let Some(value) = result.get(key).filter(|value| !value.is_null()) {
            let errors = value
                .as_object()
                .ok_or_else(|| AppError::upstream("invalid native write rejection"))?;
            if let Some((_, err)) = errors.iter().next() {
                return Err(set_error(err));
            }
        }
    }
    check_acknowledgements(request, result)
}

pub(crate) fn method_error(args: &Value) -> AppError {
    let kind = args["type"].as_str().unwrap_or("serverFail");
    match kind {
        "invalidArguments" | "unsupportedFilter" | "unsupportedSort" => AppError::invalid(
            "stalwart.invalid_request",
            "Stalwart rejected the request arguments",
        ),
        _ => AppError::upstream("native method rejected"),
    }
}

/// A JMAP `SetError` as an operator-readable error.
fn set_error(err: &Value) -> AppError {
    let kind = err["type"].as_str().unwrap_or("error");
    match kind {
        "primaryKeyViolation" => AppError::conflict("address.taken", "address is already in use"),
        "invalidProperties" => AppError::NativeInvalidProperties(
            err["properties"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|value| match value.as_str()?.split('/').next()? {
                    "nextRetry" => Some(NativeProperty::NextRetry),
                    _ => None,
                })
                .collect(),
        ),
        "notFound" => AppError::NotFound("object"),
        "objectIsLinked" => AppError::conflict(
            "stalwart.object_linked",
            "object is referenced by other Stalwart objects",
        ),
        _ => AppError::conflict("stalwart.rejected", "Stalwart rejected the change"),
    }
}

/// Correlate transport replies without discarding partial set outcomes. The mutation owner
/// either reports per-item results or calls `check_set` to require all-success acknowledgements.
fn correlated_responses(calls: &[Value], body: &Value) -> AppResult<Vec<Value>> {
    let invalid = || AppError::upstream("unexpected native response shape");
    let responses = body["methodResponses"].as_array().ok_or_else(invalid)?;
    if responses.len() != calls.len() {
        return Err(invalid());
    }
    calls
        .iter()
        .zip(responses)
        .map(|(call, response)| {
            let request = call
                .as_array()
                .filter(|v| v.len() == 3)
                .ok_or_else(invalid)?;
            let reply = response
                .as_array()
                .filter(|v| v.len() == 3)
                .ok_or_else(invalid)?;
            if request[2].as_str().is_none() || request[2] != reply[2] || !reply[1].is_object() {
                return Err(invalid());
            }
            if reply[0] == "error" {
                return Err(method_error(&reply[1]));
            }
            if request[0] != reply[0] {
                return Err(invalid());
            }
            Ok(reply[1].clone())
        })
        .collect()
}

fn check_acknowledgements(request: &Value, result: &Value) -> AppResult<()> {
    let invalid =
        || AppError::upstream("native write acknowledgement missing or malformed; outcome unknown");
    for (operation, acknowledgement) in [("create", "created"), ("update", "updated")] {
        if let Some(requested) = request.get(operation).filter(|value| !value.is_null()) {
            let requested = requested.as_object().ok_or_else(invalid)?;
            if requested.is_empty() {
                continue;
            }
            let acknowledged = result[acknowledgement].as_object().ok_or_else(invalid)?;
            for id in requested.keys() {
                let value = acknowledged.get(id).ok_or_else(invalid)?;
                if operation == "create" {
                    if value["id"].as_str().is_none_or(str::is_empty) {
                        return Err(invalid());
                    }
                } else if !value.is_null() && !value.is_object() {
                    return Err(invalid());
                }
            }
        }
    }
    if let Some(requested) = request.get("destroy").filter(|value| !value.is_null()) {
        let requested = requested.as_array().ok_or_else(invalid)?;
        if requested.is_empty() {
            return Ok(());
        }
        let acknowledged = result["destroyed"].as_array().ok_or_else(invalid)?;
        if requested
            .iter()
            .any(|id| !id.is_string() || !acknowledged.contains(id))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_set_responses_reach_the_per_item_consumer() {
        for (request, result) in [
            (
                json!({"destroy":["one","two","three"]}),
                json!({"destroyed":["one"],"notDestroyed":{"two":{"type":"forbidden"}},"oldState":"before","newState":"after"}),
            ),
            (
                json!({"update":{"one":{},"two":{},"three":{}}}),
                json!({"updated":{"one":null},"notUpdated":{"two":{"type":"forbidden"}},"oldState":"before","newState":"after"}),
            ),
        ] {
            let replies = correlated_responses(
                &[json!(["Email/set", request, "0"])],
                &json!({"methodResponses":[["Email/set", result, "0"]]}),
            )
            .expect("partial acknowledgements must reach the consumer, including unknown outcomes");
            assert_eq!(replies, vec![result]);
        }
    }

    #[test]
    fn nullable_and_empty_set_operations_need_no_acknowledgements() {
        for request in [
            json!({"create": null}),
            json!({"update": null}),
            json!({"destroy": null}),
            json!({"create": {}}),
            json!({"update": {}}),
            json!({"destroy": []}),
            json!({"create": null, "update": {}, "destroy": []}),
        ] {
            assert!(
                check_set(&request, &json!({})).is_ok(),
                "valid no-op {request}"
            );
        }
        for request in [
            json!({"create": []}),
            json!({"update": true}),
            json!({"destroy": {}}),
            json!({"create": {"id": {}}}),
            json!({"update": {"id": {}}}),
            json!({"destroy": ["id"]}),
        ] {
            assert!(
                check_acknowledgements(&request, &json!({})).is_err(),
                "invalid or unacknowledged {request}"
            );
        }
    }

    #[test]
    fn native_error_sentinel_never_enters_public_or_logged_errors() {
        let sentinel = "PRIVATE_NATIVE_SENTINEL";
        for error in [
            method_error(&json!({"type":"invalidArguments", "description":sentinel})),
            method_error(&json!({"type":sentinel, "description":sentinel})),
            set_error(&json!({"type":"primaryKeyViolation", "properties":[sentinel]})),
            set_error(&json!({"type":sentinel, "description":sentinel, "properties":[sentinel]})),
            set_error(
                &json!({"type":"invalidProperties", "description":sentinel, "properties":[sentinel, format!("recipients/{sentinel}")]}),
            ),
        ] {
            assert!(!format!("{error:?} {error}").contains(sentinel));
        }
    }

    #[test]
    fn missing_malformed_or_uncorrelated_responses_fail_closed() {
        let calls = vec![json!(["x:Http/get", {}, "0"])];
        for body in [
            json!({}),
            json!({"methodResponses":[]}),
            json!({"methodResponses":[["x:Http/get", {}, "wrong"]]}),
            json!({"methodResponses":[["x:Imap/get", {}, "0"]]}),
            json!({"methodResponses":[["x:Http/get", null, "0"]]}),
        ] {
            assert!(correlated_responses(&calls, &body).is_err());
        }
        assert!(
            correlated_responses(
                &calls,
                &json!({"methodResponses":[["x:Http/get", {}, "0"]]})
            )
            .is_ok()
        );
    }

    #[test]
    fn whole_set_consumers_require_explicit_per_item_acknowledgements() {
        for (request, valid) in [
            (
                json!({"create":{"fixed":{}}}),
                json!({"created":{"fixed":{"id":"id"}}}),
            ),
            (
                json!({"update":{"singleton":{}}}),
                json!({"updated":{"singleton":null}}),
            ),
            (json!({"destroy":["id"]}), json!({"destroyed":["id"]})),
        ] {
            for malformed in [
                json!({}),
                json!({"created":{"fixed":{}}}),
                json!({"updated":{"singleton":false}}),
                json!({"destroyed":[]}),
            ] {
                assert!(check_set(&request, &malformed).is_err());
            }
            assert!(check_set(&request, &valid).is_ok());
        }
    }

    #[tokio::test]
    async fn http_body_errors_are_sanitized_and_missing_responses_do_not_panic() {
        use axum::{Router, http::StatusCode, routing::post};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().route(
            "/jmap/",
            post(|| async { (StatusCode::BAD_GATEWAY, "PRIVATE_NATIVE_SENTINEL") }),
        );
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let client = Stalwart {
            http: reqwest::Client::new(),
            base: format!("http://{address}").parse().unwrap(),
            username: String::new(),
            password: String::new(),
        };
        let error = client.manage("x:Http/get", json!({})).await.unwrap_err();
        assert!(!format!("{error:?} {error}").contains("PRIVATE_NATIVE_SENTINEL"));
        task.abort();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().route(
            "/jmap/",
            post(|| async { axum::Json(json!({"methodResponses":[]})) }),
        );
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let mut client = client;
        client.base = format!("http://{address}").parse().unwrap();
        assert!(client.manage("x:Http/get", json!({})).await.is_err());
        task.abort();
    }
}
