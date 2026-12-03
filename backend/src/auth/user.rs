//! Mail-user OIDC and sessions, independent of operator grants and impersonation.

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::{Method, request::Parts};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::Engine as _;
use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use sqlx::{PgPool, types::Json};
use std::{path::PathBuf, sync::Arc, time::Duration as StdDuration};
use url::Url;
use utoipa::ToSchema;
use zeroize::Zeroize as _;

use super::{
    random_token,
    token_store::{EnvelopeContext, TokenStore},
};
use crate::{
    app::UserState,
    error::{AppError, AppResult},
    jmap::{AccountBinding, UserJmap},
};

pub(crate) const SESSION_COOKIE: &str = "__Host-starmin_mail_session";
const BINDING_COOKIE: &str = "__Host-starmin_mail_sso_";
pub(crate) const CSRF_HEADER: &str = "x-mail-csrf-token";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UserAuthSettings {
    pub(crate) issuer_url: Url,
    pub(crate) client_id: String,
    pub(crate) token_key_file: PathBuf,
    pub(crate) token_key_id: String,
    pub(crate) session_ttl_seconds: i64,
    pub(crate) idle_ttl_seconds: i64,
}

pub(crate) struct UserAuth {
    settings: UserAuthSettings,
    redirect_uri: Url,
    http: reqwest::Client,
    store: TokenStore,
    metadata: tokio::sync::OnceCell<Metadata>,
}

#[derive(Deserialize)]
struct Metadata {
    issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    jwks_uri: Url,
    code_challenge_methods_supported: Vec<String>,
    token_endpoint_auth_methods_supported: Vec<String>,
    response_types_supported: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    verifier: String,
    nonce: String,
}

#[derive(Serialize, Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    expires_at: DateTime<Utc>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.verifier.zeroize();
        self.nonce.zeroize();
    }
}

impl Drop for Tokens {
    fn drop(&mut self) {
        self.access_token.zeroize();
        if let Some(refresh) = &mut self.refresh_token {
            refresh.zeroize();
        }
    }
}

impl Tokens {
    fn refresh(&mut self, response: TokenResponse) {
        self.access_token.zeroize();
        self.access_token = response.access_token;
        if let Some(replacement) = response.refresh_token {
            if let Some(old) = &mut self.refresh_token {
                old.zeroize();
            }
            self.refresh_token = Some(replacement);
        }
        self.expires_at = Utc::now() + Duration::seconds(response.expires_in);
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    token_type: String,
    expires_in: i64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ExchangeReply {
    Tokens(TokenResponse),
    Error { error: String },
}

enum ExchangeFailure {
    InvalidGrant,
    Other(AppError),
}
impl ExchangeFailure {
    fn into_app_error(self) -> AppError {
        match self {
            Self::InvalidGrant => AppError::Unauthorized,
            Self::Other(error) => error,
        }
    }
}

/// Actor for a locally verified session; display fields are server-owned database snapshots.
struct SessionActor<'a> {
    row: &'a SessionRow,
    ip: &'a str,
    login: &'a str,
}
impl crate::audit::AuditActor for SessionActor<'_> {
    fn login(&self) -> &str {
        self.login
    }
    fn name(&self) -> &str {
        &self.row.display_name
    }
    fn ip(&self) -> Option<&str> {
        Some(self.ip)
    }
    fn api_token_id(&self) -> Option<i64> {
        None
    }
}

#[derive(Clone, Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    nonce: String,
    aud: serde_json::Value,
    azp: Option<String>,
    iat: i64,
    name: Option<String>,
    description: Option<String>,
}

pub(crate) struct Started {
    pub(crate) url: Url,
    pub(crate) state: String,
    pub(crate) binding: String,
}

pub(crate) struct CallbackProof<'a> {
    pub(crate) state: &'a str,
    pub(crate) binding: &'a str,
    pub(crate) code: &'a str,
    pub(crate) issuer: &'a str,
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    issuer: String,
    subject: String,
    display_name: String,
    csrf_token: String,
    account_binding: Json<AccountBinding>,
    token_ciphertext: Vec<u8>,
    key_id: String,
}

/// A verified local credential, with its row locked until profile read, grant resolution or logout.
pub(crate) struct LocalSession {
    row: SessionRow,
    tokens: Tokens,
    token_hash: Vec<u8>,
    tx: sqlx::Transaction<'static, sqlx::Postgres>,
    ip: String,
}

// Server-owned login snapshot, not a current native directory view or a JMAP grant.
// Profile fields are not authenticated contents of the encrypted credential envelope.
#[derive(Serialize, ToSchema)]
pub(crate) struct UserMe {
    pub(crate) issuer: String,
    pub(crate) subject: String,
    pub(crate) username: String,
    pub(crate) name: String,
    /// Send as X-Mail-CSRF-Token on mutations. Never reuse the operator CSRF token.
    pub(crate) csrf_token: String,
}

impl LocalSession {
    pub(crate) async fn profile(self) -> AppResult<UserMe> {
        let Self { row, tx, .. } = self;
        // Release the read lock without renewing credentials or extending either expiry.
        tx.commit().await?;
        Ok(UserMe {
            issuer: row.issuer,
            subject: row.subject,
            username: row.account_binding.0.username,
            name: row.display_name,
            csrf_token: row.csrf_token,
        })
    }
}

/// The user's own native account binding is the authority, not an email claim.
pub(crate) struct User {
    pub(crate) issuer: String,
    pub(crate) subject: String,
    pub(crate) name: String,
    pub(crate) ip: String,
    pub(crate) jmap: UserJmap,
    pub(crate) csrf_token: String,
}

/// Before code verification there is only a browser flow, not a claimed user identity.
struct AuthFlowActor<'a> {
    ip: Option<&'a str>,
}

impl crate::audit::AuditActor for AuthFlowActor<'_> {
    fn login(&self) -> &'static str {
        "oidc-flow"
    }
    fn name(&self) -> &'static str {
        "Unauthenticated sign-in flow"
    }
    fn ip(&self) -> Option<&str> {
        self.ip
    }
    fn api_token_id(&self) -> Option<i64> {
        None
    }
}

impl crate::audit::AuditActor for User {
    fn login(&self) -> &str {
        &self.jmap.account_binding().username
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn ip(&self) -> Option<&str> {
        Some(&self.ip)
    }
    fn api_token_id(&self) -> Option<i64> {
        None
    }
}

fn secure_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.query().is_none()
}

pub(crate) fn hash(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}

fn interval_seconds(value: i64) -> AppResult<f64> {
    u32::try_from(value)
        .map(f64::from)
        .map_err(|_| AppError::Unauthorized)
}

async fn read_auth_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> AppResult<T> {
    if !response.status().is_success() {
        return Err(AppError::Unauthorized);
    }
    read_auth_body(response).await
}

async fn read_auth_body<T: serde::de::DeserializeOwned>(
    mut response: reqwest::Response,
) -> AppResult<T> {
    const LIMIT: usize = 1024 * 1024;
    if response.content_length().is_some_and(|n| n > 1_048_576) {
        return Err(AppError::Unauthorized);
    }
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(|_| AppError::Unauthorized)? {
        if bytes.len().saturating_add(chunk.len()) > LIMIT {
            return Err(AppError::Unauthorized);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| AppError::Unauthorized)
}

pub(crate) fn client_ip(
    peer: std::net::SocketAddr,
    headers: &axum::http::HeaderMap,
    state: &UserState,
) -> String {
    let peer = peer.ip();
    let ip = if state.settings.server.trusted_proxies.contains(&peer) {
        headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(peer)
    } else {
        peer
    };
    ip.to_string()
}

fn opaque(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(crate) fn binding_cookie_name(state: &str) -> String {
    format!(
        "{BINDING_COOKIE}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash(state))
    )
}

pub(crate) fn cookie(name: String, value: String, ttl: i64) -> Cookie<'static> {
    Cookie::build((name, value))
        .path("/")
        .secure(true)
        .http_only(true)
        .same_site(SameSite::Lax)
        .max_age(cookie::time::Duration::seconds(ttl))
        .build()
}

fn signing_header(id_token: &str) -> AppResult<jsonwebtoken::Header> {
    let header = decode_header(id_token).map_err(|_| AppError::Unauthorized)?;
    // A public client has no shared signing secret. Never accept HMAC or alg=none.
    if !matches!(
        header.alg,
        Algorithm::RS256
            | Algorithm::RS384
            | Algorithm::RS512
            | Algorithm::PS256
            | Algorithm::PS384
            | Algorithm::PS512
            | Algorithm::ES256
            | Algorithm::ES384
    ) {
        return Err(AppError::Unauthorized);
    }
    Ok(header)
}

fn verify_id_token(
    id_token: &str,
    nonce: &str,
    issuer: &str,
    client_id: &str,
    keys: &JwkSet,
) -> AppResult<Claims> {
    let header = signing_header(id_token)?;
    let jwk = keys
        .find(header.kid.as_deref().ok_or(AppError::Unauthorized)?)
        .ok_or(AppError::Unauthorized)?;
    let key = DecodingKey::from_jwk(jwk).map_err(|_| AppError::Unauthorized)?;
    let mut validation = Validation::new(header.alg);
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[client_id]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub", "iat"]);
    validation.validate_nbf = true;
    validation.leeway = 0;
    let claims = decode::<Claims>(id_token, &key, &validation)
        .map_err(|_| AppError::Unauthorized)?
        .claims;
    if claims.nonce != nonce
        || claims.sub.is_empty()
        || claims.sub.len() > 1024
        || claims.iat > Utc::now().timestamp()
        || claims.azp.as_ref().is_some_and(|value| value != client_id)
        || (claims.aud.as_array().is_some_and(|a| a.len() > 1)
            && claims.azp.as_deref() != Some(client_id))
    {
        return Err(AppError::Unauthorized);
    }
    Ok(claims)
}

#[derive(Clone, Copy)]
enum CallbackPhase {
    Metadata,
    Proof,
    Pending,
    Exchange,
    Identity,
    Binding,
    Session,
}

impl CallbackPhase {
    const fn name(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Proof => "proof",
            Self::Pending => "pending",
            Self::Exchange => "exchange",
            Self::Identity => "identity",
            Self::Binding => "binding",
            Self::Session => "session",
        }
    }
}

/// The callback redirects on failure, so its HTTP status cannot diagnose a rejected login.
/// Log only a closed phase/kind vocabulary, never the error cause or OAuth input.
fn callback_failure(phase: CallbackPhase, error: AppError) -> AppError {
    let kind = match &error {
        AppError::Unauthorized => "unauthorized",
        AppError::Forbidden => "forbidden",
        AppError::TooManyRequests => "rate-limited",
        AppError::Upstream(_) => "upstream",
        AppError::Internal(_) => "internal",
        _ => "rejected",
    };
    tracing::warn!(phase = phase.name(), kind, "personal_auth_callback_failed");
    error
}

impl UserAuth {
    pub(crate) fn new(settings: &UserAuthSettings, public_origin: &Url) -> std::io::Result<Self> {
        if !secure_url(&settings.issuer_url)
            || !secure_url(public_origin)
            || public_origin.path() != "/"
            || settings.client_id.is_empty()
            || settings.client_id.len() > 256
            || settings.client_id.chars().any(char::is_control)
            || !(60..=2_592_000).contains(&settings.session_ttl_seconds)
            || !(60..=settings.session_ttl_seconds).contains(&settings.idle_ttl_seconds)
        {
            return Err(std::io::Error::other(
                "invalid mail authentication settings",
            ));
        }
        Ok(Self {
            settings: settings.clone(),
            redirect_uri: public_origin
                .join("/api/v1/auth/sso/callback")
                .map_err(std::io::Error::other)?,
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(StdDuration::from_secs(15))
                .build()
                .map_err(std::io::Error::other)?,
            store: TokenStore::new(&settings.token_key_file, &settings.token_key_id)?,
            metadata: tokio::sync::OnceCell::new(),
        })
    }

    async fn metadata(&self) -> AppResult<&Metadata> {
        self.metadata
            .get_or_try_init(|| async {
                let url = format!(
                    "{}/.well-known/openid-configuration",
                    self.settings.issuer_url.as_str().trim_end_matches('/')
                );
                let metadata: Metadata = read_auth_json(
                    self.http
                        .get(url)
                        .send()
                        .await
                        .map_err(|_| AppError::Unauthorized)?,
                )
                .await?;
                if Url::parse(&metadata.issuer).ok().as_ref() != Some(&self.settings.issuer_url)
                    || ![
                        &metadata.authorization_endpoint,
                        &metadata.token_endpoint,
                        &metadata.jwks_uri,
                    ]
                    .into_iter()
                    .all(|url| secure_url(url) && url.origin() == self.settings.issuer_url.origin())
                    || !metadata
                        .code_challenge_methods_supported
                        .iter()
                        .any(|v| v == "S256")
                    || !metadata
                        .token_endpoint_auth_methods_supported
                        .iter()
                        .any(|v| v == "none")
                    || !metadata
                        .response_types_supported
                        .iter()
                        .any(|v| v == "code")
                {
                    return Err(AppError::Unauthorized);
                }
                Ok(metadata)
            })
            .await
    }

    pub(crate) async fn start(&self, db: &PgPool, ip: Option<&str>) -> AppResult<Started> {
        let metadata = self.metadata().await?;
        let state = random_token();
        let binding = random_token();
        let pending = Pending {
            verifier: random_token(),
            nonce: random_token(),
        };
        let state_hash = hash(&state);
        let context = EnvelopeContext::Pending {
            issuer: self.settings.issuer_url.as_str(),
            state: &state_hash,
        };
        let ciphertext = self.store.seal(&context, &pending)?;
        let actor = AuthFlowActor { ip };
        crate::audit::run(db, &actor, "mail.auth.flow.start", "oidc", serde_json::json!({"issuer": metadata.issuer}), async {
            sqlx::query("DELETE FROM mail_sso_logins WHERE expires_at <= now()")
                .execute(db).await?;
            sqlx::query("DELETE FROM mail_sessions WHERE absolute_expires_at <= now() OR idle_expires_at <= now()")
                .execute(db).await?;
            sqlx::query("INSERT INTO mail_sso_logins (state_hash, binding_hash, pending_ciphertext, key_id) VALUES ($1,$2,$3,$4)")
                .bind(state_hash).bind(hash(&binding)).bind(ciphertext).bind(self.store.key_id()).execute(db).await?;
            Ok(())
        }).await?;
        let mut url = metadata.authorization_endpoint.clone();
        url.query_pairs_mut().append_pair("client_id", &self.settings.client_id)
            .append_pair("response_type", "code").append_pair("scope", "openid offline_access urn:ietf:params:oauth:scope:mail urn:ietf:params:oauth:scope:contacts urn:ietf:params:oauth:scope:calendars")
            .append_pair("redirect_uri", self.redirect_uri.as_str()).append_pair("state", &state)
            .append_pair("nonce", &pending.nonce).append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash(&pending.verifier)));
        Ok(Started {
            url,
            state,
            binding,
        })
    }

    async fn exchange(&self, form: &[(&str, &str)]) -> Result<TokenResponse, ExchangeFailure> {
        let endpoint = self
            .metadata()
            .await
            .map_err(ExchangeFailure::Other)?
            .token_endpoint
            .clone();
        let reply = self
            .http
            .post(endpoint)
            .form(form)
            .send()
            .await
            .map_err(|_| ExchangeFailure::Other(AppError::Unauthorized))?;
        let success = reply.status().is_success();
        let response = match read_auth_body::<ExchangeReply>(reply)
            .await
            .map_err(ExchangeFailure::Other)?
        {
            ExchangeReply::Error { error } if error == "invalid_grant" => {
                return Err(ExchangeFailure::InvalidGrant);
            }
            ExchangeReply::Tokens(tokens) if success => tokens,
            _ => return Err(ExchangeFailure::Other(AppError::Unauthorized)),
        };
        if !response.token_type.eq_ignore_ascii_case("bearer")
            || response.access_token.is_empty()
            || !(1..=2_592_000).contains(&response.expires_in)
            || response
                .refresh_token
                .as_ref()
                .is_some_and(String::is_empty)
        {
            return Err(ExchangeFailure::Other(AppError::Unauthorized));
        }
        Ok(response)
    }

    async fn verify(&self, id_token: &str, nonce: &str) -> AppResult<Claims> {
        signing_header(id_token)?;
        let keys: JwkSet = read_auth_json(
            self.http
                .get(self.metadata().await?.jwks_uri.clone())
                .send()
                .await
                .map_err(|_| AppError::Unauthorized)?,
        )
        .await?;
        verify_id_token(
            id_token,
            nonce,
            &self.metadata().await?.issuer,
            &self.settings.client_id,
            &keys,
        )
    }

    async fn consume_pending(
        &self,
        db: &PgPool,
        pending_state: &str,
        binding: &str,
        ip: Option<&str>,
    ) -> AppResult<Pending> {
        if !opaque(pending_state) || !opaque(binding) {
            return Err(AppError::Unauthorized);
        }
        let state_hash = hash(pending_state);
        let actor = AuthFlowActor { ip };
        crate::audit::run(db, &actor, "mail.auth.flow.consume", "oidc", serde_json::json!({"issuer": self.settings.issuer_url}), async {
            let row: (Vec<u8>, String) = sqlx::query_as("DELETE FROM mail_sso_logins WHERE state_hash=$1 AND binding_hash=$2 AND expires_at > now() RETURNING pending_ciphertext,key_id")
                .bind(&state_hash).bind(hash(binding)).fetch_optional(db).await?.ok_or(AppError::Unauthorized)?;
            let context = EnvelopeContext::Pending { issuer: self.settings.issuer_url.as_str(), state: &state_hash };
            self.store.open(&context, &row.1, &row.0)
        }).await
    }

    pub(crate) async fn finish(
        &self,
        state: &UserState,
        proof: CallbackProof<'_>,
        ip: String,
    ) -> AppResult<(String, User)> {
        if !opaque(proof.state)
            || !opaque(proof.binding)
            || proof.code.is_empty()
            || proof.code.len() > 8192
            || proof.issuer
                != self
                    .metadata()
                    .await
                    .map_err(|error| callback_failure(CallbackPhase::Metadata, error))?
                    .issuer
        {
            return Err(callback_failure(
                CallbackPhase::Proof,
                AppError::Unauthorized,
            ));
        }
        // Atomic consumption occurs before any network request; mismatch cannot burn another flow.
        let pending = self
            .consume_pending(&state.db, proof.state, proof.binding, Some(&ip))
            .await
            .map_err(|error| callback_failure(CallbackPhase::Pending, error))?;
        let response = self
            .exchange(&[
                ("grant_type", "authorization_code"),
                ("client_id", &self.settings.client_id),
                ("redirect_uri", self.redirect_uri.as_str()),
                ("code", proof.code),
                ("code_verifier", &pending.verifier),
            ])
            .await
            .map_err(ExchangeFailure::into_app_error)
            .map_err(|error| callback_failure(CallbackPhase::Exchange, error))?;
        let claims = self
            .verify(
                response.id_token.as_deref().ok_or_else(|| {
                    callback_failure(CallbackPhase::Identity, AppError::Unauthorized)
                })?,
                &pending.nonce,
            )
            .await
            .map_err(|error| callback_failure(CallbackPhase::Identity, error))?;
        // A valid OIDC identity is insufficient: Stalwart itself must accept this bearer.
        let jmap = state
            .jmap
            .bind(&response.access_token)
            .await
            .map_err(|error| callback_failure(CallbackPhase::Binding, error))?;
        let token = random_token();
        let token_hash = hash(&token);
        let tokens = Tokens {
            access_token: response.access_token,
            refresh_token: response.refresh_token,
            expires_at: Utc::now() + Duration::seconds(response.expires_in),
        };
        let user = User {
            issuer: claims.iss,
            subject: claims.sub,
            name: claims
                .name
                .or(claims.description)
                .unwrap_or_else(|| jmap.account_binding().username.clone()),
            ip,
            jmap,
            csrf_token: random_token(),
        };
        let context = EnvelopeContext::Session {
            issuer: &user.issuer,
            subject: &user.subject,
            session: &token_hash,
        };
        let ciphertext = self
            .store
            .seal(&context, &tokens)
            .map_err(|error| callback_failure(CallbackPhase::Session, error))?;
        crate::audit::run(&state.db, &user, "mail.auth.login", &user.subject, serde_json::json!({"issuer": user.issuer}), async {
            sqlx::query("INSERT INTO mail_sessions (token_hash,csrf_token,issuer,subject,display_name,account_binding,token_ciphertext,key_id,absolute_expires_at,idle_expires_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,now()+make_interval(secs=>$9),now()+make_interval(secs=>$10))")
                .bind(&token_hash).bind(&user.csrf_token).bind(&user.issuer).bind(&user.subject).bind(&user.name)
                .bind(Json(user.jmap.account_binding())).bind(ciphertext).bind(self.store.key_id())
                .bind(interval_seconds(self.settings.session_ttl_seconds)?).bind(interval_seconds(self.settings.idle_ttl_seconds)?)
                .execute(&state.db).await?;
            Ok(())
        }).await.map_err(|error| callback_failure(CallbackPhase::Session, error))?;
        Ok((token, user))
    }

    pub(crate) fn ttl(&self) -> i64 {
        self.settings.session_ttl_seconds
    }

    async fn authenticate_local(
        &self,
        state: &UserState,
        token: &str,
        csrf: Option<&str>,
        mutating: bool,
        ip: String,
    ) -> AppResult<LocalSession> {
        if !opaque(token) {
            return Err(AppError::Unauthorized);
        }
        let token_hash = hash(token);
        let mut tx = state.db.begin().await?;
        // PostgreSQL row lock serializes refresh across requests AND server processes.
        let row: SessionRow = sqlx::query_as("SELECT issuer,subject,display_name,csrf_token,account_binding,token_ciphertext,key_id FROM mail_sessions WHERE token_hash=$1 AND absolute_expires_at>now() AND idle_expires_at>now() FOR UPDATE")
            .bind(&token_hash).fetch_optional(&mut *tx).await?.ok_or(AppError::Unauthorized)?;
        let issuer = Url::parse(&row.issuer).map_err(|_| AppError::Unauthorized)?;
        if !secure_url(&issuer) || issuer != self.settings.issuer_url {
            return Err(AppError::Unauthorized);
        }
        if mutating && csrf != Some(row.csrf_token.as_str()) {
            return Err(AppError::Forbidden);
        }
        let context = EnvelopeContext::Session {
            issuer: &row.issuer,
            subject: &row.subject,
            session: &token_hash,
        };
        let tokens: Tokens = self
            .store
            .open(&context, &row.key_id, &row.token_ciphertext)?;
        Ok(LocalSession {
            row,
            tokens,
            token_hash,
            tx,
            ip,
        })
    }

    async fn resolve(&self, state: &UserState, session: LocalSession) -> AppResult<User> {
        let LocalSession {
            row,
            mut tokens,
            token_hash,
            mut tx,
            ip,
        } = session;
        let context = EnvelopeContext::Session {
            issuer: &row.issuer,
            subject: &row.subject,
            session: &token_hash,
        };
        let mut renewed_ciphertext = None;
        if tokens.expires_at <= Utc::now() + Duration::seconds(30) {
            let refresh = tokens
                .refresh_token
                .as_deref()
                .ok_or(AppError::Unauthorized)?;
            let result = self
                .exchange(&[
                    ("grant_type", "refresh_token"),
                    ("client_id", &self.settings.client_id),
                    ("refresh_token", refresh),
                ])
                .await;
            match result {
                Ok(response) => {
                    tokens.refresh(response);
                    renewed_ciphertext = Some(self.store.seal(&context, &tokens)?);
                }
                Err(ExchangeFailure::InvalidGrant) => {
                    invalidate_session(&state.db, tx, &token_hash, &row, &ip, "invalid_grant")
                        .await?;
                    return Err(AppError::Unauthorized);
                }
                Err(error) => return Err(error.into_app_error()),
            }
        }
        // A native refresh may rotate the old credential irreversibly. Persist it
        // under the row lock before any fallible JMAP check, without extending idle life.
        // A request still receives no user grant until the fixed native binding matches.
        if let Some(ciphertext) = renewed_ciphertext {
            let actor = SessionActor {
                row: &row,
                ip: &ip,
                login: &row.subject,
            };
            crate::audit::run(&state.db, &actor, "mail.auth.session.refresh", &row.subject, serde_json::json!({"issuer": row.issuer}), async {
                sqlx::query("UPDATE mail_sessions SET token_ciphertext=$2,key_id=$3 WHERE token_hash=$1")
                    .bind(&token_hash).bind(ciphertext).bind(self.store.key_id()).execute(&mut *tx).await?;
                tx.commit().await?;
                Ok(())
            }).await?;
        } else {
            tx.commit().await?;
        }
        let jmap = state.jmap.bind(&tokens.access_token).await?;
        if jmap.account_binding() != &row.account_binding.0 {
            let tx = state.db.begin().await?;
            invalidate_session(&state.db, tx, &token_hash, &row, &ip, "binding_changed").await?;
            return Err(AppError::Unauthorized);
        }
        let binding = row.account_binding;
        let user = User {
            issuer: row.issuer,
            subject: row.subject,
            name: row.display_name,
            ip,
            jmap,
            csrf_token: row.csrf_token,
        };
        crate::audit::run(&state.db, &user, "mail.auth.session", &user.subject, serde_json::json!({"issuer": user.issuer}), async {
            // Never rewrite a credential snapshot here: another request may have
            // renewed it after the lock was released. Logout/expiry must also win.
            let updated = sqlx::query("UPDATE mail_sessions SET idle_expires_at=LEAST(absolute_expires_at, now()+make_interval(secs=>$2)) WHERE token_hash=$1 AND issuer=$3 AND subject=$4 AND account_binding=$5 AND absolute_expires_at>now() AND idle_expires_at>now()")
                .bind(token_hash).bind(interval_seconds(self.settings.idle_ttl_seconds)?)
                .bind(&user.issuer).bind(&user.subject).bind(binding).execute(&state.db).await?.rows_affected();
            if updated != 1 { return Err(AppError::Unauthorized); }
            Ok(())
        }).await?;
        Ok(user)
    }
}

impl FromRequestParts<Arc<UserState>> for LocalSession {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &Arc<UserState>) -> AppResult<Self> {
        let auth = state.auth.as_ref().ok_or(AppError::Unauthorized)?;
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar
            .get(SESSION_COOKIE)
            .ok_or(AppError::Unauthorized)?
            .value();
        let csrf = parts.headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok());
        let ip = parts
            .extensions
            .get::<ConnectInfo<std::net::SocketAddr>>()
            .map(|peer| client_ip(peer.0, &parts.headers, state))
            .unwrap_or_default();
        auth.authenticate_local(
            state,
            token,
            csrf,
            !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS),
            ip,
        )
        .await
    }
}

impl FromRequestParts<Arc<UserState>> for User {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &Arc<UserState>) -> AppResult<Self> {
        let session = LocalSession::from_request_parts(parts, state).await?;
        state
            .auth
            .as_ref()
            .ok_or(AppError::Unauthorized)?
            .resolve(state, session)
            .await
    }
}

pub(crate) async fn logout(
    state: &UserState,
    session: LocalSession,
    jar: CookieJar,
) -> AppResult<CookieJar> {
    let LocalSession {
        row,
        token_hash,
        mut tx,
        ip,
        tokens: _tokens,
    } = session;
    let actor = SessionActor {
        row: &row,
        ip: &ip,
        login: &row.account_binding.0.username,
    };
    crate::audit::run(
        &state.db,
        &actor,
        "mail.auth.logout",
        &row.subject,
        serde_json::json!({"issuer": row.issuer}),
        async {
            // Deleting the complete row erases all token ciphertext; no soft-deleted credential remains.
            let deleted = sqlx::query("DELETE FROM mail_sessions WHERE token_hash=$1")
                .bind(&token_hash)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            if deleted != 1 {
                return Err(AppError::Unauthorized);
            }
            tx.commit().await?;
            Ok(())
        },
    )
    .await?;
    Ok(jar.remove(cookie(SESSION_COOKIE.into(), String::new(), 0)))
}

#[cfg(test)]
async fn erase_session(db: &PgPool, token: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM mail_sessions WHERE token_hash=$1")
        .bind(hash(token))
        .execute(db)
        .await?;
    Ok(())
}

async fn invalidate_session(
    db: &PgPool,
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    token_hash: &[u8],
    row: &SessionRow,
    ip: &str,
    reason: &str,
) -> AppResult<()> {
    let actor = SessionActor {
        row,
        ip,
        login: &row.subject,
    };
    crate::audit::run(
        db,
        &actor,
        "mail.auth.session.invalidate",
        &row.subject,
        serde_json::json!({"issuer": row.issuer, "reason": reason}),
        async {
            sqlx::query("DELETE FROM mail_sessions WHERE token_hash=$1")
                .bind(token_hash)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok(())
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_diagnostics_preserve_errors_without_logging_private_causes() {
        #[derive(Clone)]
        struct Capture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

        impl std::io::Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let output = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let capture = Capture(output.clone());
        let subscriber = tracing_subscriber::fmt()
            .json()
            .without_time()
            .with_writer(move || capture.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            for (phase, error) in [
                (CallbackPhase::Metadata, AppError::Unauthorized),
                (CallbackPhase::Proof, AppError::Unauthorized),
                (CallbackPhase::Pending, AppError::Forbidden),
                (CallbackPhase::Exchange, AppError::TooManyRequests),
                (CallbackPhase::Identity, AppError::upstream("PRIVATE_CAUSE")),
                (CallbackPhase::Binding, AppError::internal("PRIVATE_CAUSE")),
                (
                    CallbackPhase::Session,
                    AppError::invalid("PRIVATE_CODE", "PRIVATE_MESSAGE"),
                ),
            ] {
                let original = format!("{error:?}");
                assert_eq!(format!("{:?}", callback_failure(phase, error)), original);
            }
        });
        let output = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert!(!output.contains("PRIVATE_"));
        let fields: Vec<serde_json::Value> = output
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["fields"].clone())
            .collect();
        let expected = [
            ("metadata", "unauthorized"),
            ("proof", "unauthorized"),
            ("pending", "forbidden"),
            ("exchange", "rate-limited"),
            ("identity", "upstream"),
            ("binding", "internal"),
            ("session", "rejected"),
        ];
        assert_eq!(fields.len(), expected.len());
        for (fields, (phase, kind)) in fields.iter().zip(expected) {
            assert_eq!(
                fields,
                &serde_json::json!({
                    "message": "personal_auth_callback_failed", "phase": phase, "kind": kind
                })
            );
        }
    }
    use axum::http::StatusCode;
    #[test]
    fn cookies_are_host_bound_and_operator_independent() {
        let cookie = cookie(SESSION_COOKIE.into(), "synthetic".into(), 600);
        assert_eq!(cookie.secure(), Some(true));
        assert_eq!(cookie.http_only(), Some(true));
        assert_eq!(cookie.path(), Some("/"));
        assert_eq!(cookie.domain(), None);
        assert_eq!(cookie.same_site(), Some(SameSite::Lax));
        assert_ne!(SESSION_COOKIE, super::super::SESSION_COOKIE);
        assert_ne!(CSRF_HEADER, super::super::CSRF_HEADER);
        assert_ne!(binding_cookie_name("one"), binding_cookie_name("two"));
    }
    #[test]
    fn opaque_values_and_endpoints_are_bounded() {
        assert!(opaque(&random_token()));
        assert!(!opaque(""));
        assert!(!opaque(&"a".repeat(44)));
        assert!(!secure_url(&Url::parse("http://example.com/").unwrap()));
        assert!(!secure_url(
            &Url::parse("https://example.com/#fragment").unwrap()
        ));
        assert!(secure_url(&Url::parse("https://example.com/").unwrap()));
    }

    #[test]
    fn refresh_retains_omitted_replacement_and_rotates_explicit_replacement() {
        let mut tokens = Tokens {
            access_token: "old-access".into(),
            refresh_token: Some("old-refresh".into()),
            expires_at: Utc::now(),
        };
        tokens.refresh(TokenResponse {
            access_token: "new-access".into(),
            refresh_token: None,
            id_token: None,
            token_type: "Bearer".into(),
            expires_in: 3600,
        });
        assert_eq!(tokens.access_token, "new-access");
        assert_eq!(tokens.refresh_token.as_deref(), Some("old-refresh"));
        tokens.refresh(TokenResponse {
            access_token: "next-access".into(),
            refresh_token: Some("new-refresh".into()),
            id_token: None,
            token_type: "Bearer".into(),
            expires_in: 3600,
        });
        assert_eq!(tokens.refresh_token.as_deref(), Some("new-refresh"));
    }

    struct AuthenticationFixture {
        auth: UserAuth,
        key: PathBuf,
    }
    impl AuthenticationFixture {
        fn new() -> Self {
            use std::{io::Write as _, os::unix::fs::OpenOptionsExt as _};
            let key = std::env::temp_dir().join(format!("starmin-mail-key-{}", random_token()));
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&key)
                .unwrap();
            let mut key_bytes = zeroize::Zeroizing::new([0; 32]);
            rand::Rng::fill_bytes(&mut rand::rng(), &mut *key_bytes);
            file.write_all(&*key_bytes).unwrap();
            let settings = UserAuthSettings {
                issuer_url: "https://example.com".parse().unwrap(),
                client_id: "test".into(),
                token_key_file: key.clone(),
                token_key_id: "test".into(),
                session_ttl_seconds: 3600,
                idle_ttl_seconds: 600,
            };
            let auth = UserAuth::new(&settings, &"https://example.org".parse().unwrap()).unwrap();
            auth.metadata
                .set(Metadata {
                    issuer: settings.issuer_url.to_string(),
                    authorization_endpoint: "https://example.com/login".parse().unwrap(),
                    token_endpoint: "https://example.com/auth/token".parse().unwrap(),
                    jwks_uri: "https://example.com/auth/jwks.json".parse().unwrap(),
                    code_challenge_methods_supported: vec!["S256".into()],
                    token_endpoint_auth_methods_supported: vec!["none".into()],
                    response_types_supported: vec!["code".into()],
                })
                .unwrap_or_else(|_| panic!("set metadata"));
            Self { auth, key }
        }
    }
    impl Drop for AuthenticationFixture {
        fn drop(&mut self) {
            std::fs::remove_file(&self.key).unwrap();
        }
    }

    async fn test_pool() -> Option<PgPool> {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("STARMIN_TEST_REQUIRE_DB").as_deref() != Ok("1"),
                "DATABASE_URL is required"
            );
            return None;
        };
        let pool = PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        Some(pool)
    }

    #[tokio::test]
    async fn pending_is_browser_bound_single_use_and_expiring() {
        let Some(db) = test_pool().await else {
            return;
        };
        let fixture = AuthenticationFixture::new();
        let started = fixture.auth.start(&db, None).await.unwrap();
        let wrong_binding = random_token();
        assert!(
            fixture
                .auth
                .consume_pending(&db, &started.state, &wrong_binding, None)
                .await
                .is_err()
        );
        let pending = fixture
            .auth
            .consume_pending(&db, &started.state, &started.binding, None)
            .await
            .unwrap();
        assert!(opaque(&pending.verifier));
        assert!(opaque(&pending.nonce));
        assert!(
            fixture
                .auth
                .consume_pending(&db, &started.state, &started.binding, None)
                .await
                .is_err()
        );
        let expired = fixture.auth.start(&db, None).await.unwrap();
        sqlx::query(
            "UPDATE mail_sso_logins SET expires_at=now()-interval '1 second' WHERE state_hash=$1",
        )
        .bind(hash(&expired.state))
        .execute(&db)
        .await
        .unwrap();
        assert!(
            fixture
                .auth
                .consume_pending(&db, &expired.state, &expired.binding, None)
                .await
                .is_err()
        );
        sqlx::query("DELETE FROM mail_sso_logins WHERE state_hash=$1")
            .bind(hash(&expired.state))
            .execute(&db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn concurrent_callbacks_consume_exactly_once() {
        let Some(db) = test_pool().await else {
            return;
        };
        let fixture = AuthenticationFixture::new();
        let started = fixture.auth.start(&db, None).await.unwrap();
        let (first, second) = tokio::join!(
            fixture
                .auth
                .consume_pending(&db, &started.state, &started.binding, None),
            fixture
                .auth
                .consume_pending(&db, &started.state, &started.binding, None)
        );
        assert_ne!(first.is_ok(), second.is_ok());
    }

    #[tokio::test]
    async fn symmetric_id_tokens_are_rejected_before_network() {
        let fixture = AuthenticationFixture::new();
        let jwt = jsonwebtoken::encode(
            &jsonwebtoken::Header::new(Algorithm::HS256),
            &serde_json::json!({"sub":"test"}),
            &jsonwebtoken::EncodingKey::from_secret(random_token().as_bytes()),
        )
        .unwrap();
        assert!(fixture.auth.verify(&jwt, "test").await.is_err());
    }

    struct SigningFixture {
        key: jsonwebtoken::EncodingKey,
        keys: JwkSet,
    }

    impl SigningFixture {
        fn new() -> Self {
            use p256::{
                elliptic_curve::{Generate as _, sec1::ToSec1Point as _},
                pkcs8::{EncodePrivateKey as _, LineEnding},
            };
            let secret = p256::SecretKey::generate_from_rng(&mut rand::rng());
            let point = secret.public_key().to_sec1_point(false);
            let encode =
                |value: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value);
            let keys = serde_json::from_value(serde_json::json!({"keys":[{
                "kty":"EC", "crv":"P-256", "alg":"ES256", "use":"sig", "kid":"test",
                "x":encode(point.x().unwrap()), "y":encode(point.y().unwrap())
            }]}))
            .unwrap();
            let pem = secret.to_pkcs8_pem(LineEnding::LF).unwrap();
            let key = jsonwebtoken::EncodingKey::from_ec_pem(pem.as_bytes()).unwrap();
            Self { key, keys }
        }

        fn sign(&self, claims: &serde_json::Value) -> String {
            let mut header = jsonwebtoken::Header::new(Algorithm::ES256);
            header.kid = Some("test".into());
            jsonwebtoken::encode(&header, claims, &self.key).unwrap()
        }
    }

    #[test]
    fn asymmetric_oidc_signature_and_claims_are_verified() {
        let fixture = SigningFixture::new();
        let now = Utc::now().timestamp();
        let claims = serde_json::json!({"iss":"https://example.com", "sub":"test", "aud":"test",
            "nonce":"test-nonce", "iat":now-1, "nbf":now-1, "exp":now+300});
        let token = fixture.sign(&claims);
        assert_eq!(
            verify_id_token(
                &token,
                "test-nonce",
                "https://example.com",
                "test",
                &fixture.keys
            )
            .unwrap()
            .sub,
            "test"
        );
        for (field, value) in [
            ("iss", serde_json::json!("https://example.org")),
            ("aud", serde_json::json!("other-client")),
            ("nonce", serde_json::json!("other-nonce")),
            ("exp", serde_json::json!(now - 10)),
            ("nbf", serde_json::json!(now + 300)),
            ("iat", serde_json::json!(now + 300)),
            ("sub", serde_json::json!("")),
            ("azp", serde_json::json!("other-client")),
            ("aud", serde_json::json!(["test", "other-client"])),
        ] {
            let mut changed = claims.clone();
            changed[field] = value;
            assert!(
                verify_id_token(
                    &fixture.sign(&changed),
                    "test-nonce",
                    "https://example.com",
                    "test",
                    &fixture.keys
                )
                .is_err(),
                "rejected claim: {field}"
            );
        }
        for field in ["exp", "iss", "aud", "sub", "nonce", "iat"] {
            let mut changed = claims.clone();
            changed.as_object_mut().unwrap().remove(field);
            assert!(
                verify_id_token(
                    &fixture.sign(&changed),
                    "test-nonce",
                    "https://example.com",
                    "test",
                    &fixture.keys
                )
                .is_err()
            );
        }
    }

    #[test]
    fn asymmetric_tokens_reject_other_keys_tamper_and_algorithms() {
        let fixture = SigningFixture::new();
        let now = Utc::now().timestamp();
        let claims = serde_json::json!({"iss":"https://example.com", "sub":"test", "aud":"test",
            "nonce":"test-nonce", "iat":now-1, "nbf":now-1, "exp":now+300});
        let token = fixture.sign(&claims);
        let other = SigningFixture::new();
        assert!(
            verify_id_token(
                &token,
                "test-nonce",
                "https://example.com",
                "test",
                &other.keys
            )
            .is_err()
        );
        assert!(
            verify_id_token(
                &token,
                "test-nonce",
                "https://example.com",
                "test",
                &JwkSet { keys: vec![] }
            )
            .is_err()
        );
        let mut pieces: Vec<String> = token.split('.').map(str::to_owned).collect();
        let mut signature = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(&pieces[2])
            .unwrap();
        signature[0] ^= 1;
        pieces[2] = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(signature);
        assert!(
            verify_id_token(
                &pieces.join("."),
                "test-nonce",
                "https://example.com",
                "test",
                &fixture.keys
            )
            .is_err()
        );
        let mut pieces: Vec<String> = token.split('.').map(str::to_owned).collect();
        for alg in ["HS256", "none", "RS256"] {
            pieces[0] = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(&serde_json::json!({"alg":alg,"kid":"test"})).unwrap());
            assert!(
                verify_id_token(
                    &pieces.join("."),
                    "test-nonce",
                    "https://example.com",
                    "test",
                    &fixture.keys
                )
                .is_err()
            );
        }
    }

    #[tokio::test]
    async fn logout_erases_ciphertext_without_touching_other_sessions() {
        let Some(db) = test_pool().await else {
            return;
        };
        let fixture = AuthenticationFixture::new();
        let first = random_token();
        let second = random_token();
        for token in [&first, &second] {
            let tokens = Tokens {
                access_token: "synthetic-access".into(),
                refresh_token: Some("synthetic-refresh".into()),
                expires_at: Utc::now() + Duration::hours(1),
            };
            let ciphertext = fixture
                .auth
                .store
                .seal(
                    &EnvelopeContext::Session {
                        issuer: "https://example.com",
                        subject: "test",
                        session: &hash(token),
                    },
                    &tokens,
                )
                .unwrap();
            sqlx::query("INSERT INTO mail_sessions (token_hash,csrf_token,issuer,subject,display_name,account_binding,token_ciphertext,key_id,absolute_expires_at,idle_expires_at) VALUES ($1,$2,'https://example.com','test','Test','{}',$3,'test',now()+interval '1 hour',now()+interval '10 minutes')")
                .bind(hash(token)).bind(random_token()).bind(ciphertext).execute(&db).await.unwrap();
        }
        erase_session(&db, &first).await.unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM mail_sessions WHERE token_hash=$1")
                .bind(hash(&first))
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(count, 0);
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM mail_sessions WHERE token_hash=$1")
                .bind(hash(&second))
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(count, 1);
        erase_session(&db, &second).await.unwrap();
    }

    struct ProtocolState {
        access: String,
        refresh: String,
        replacement_access: String,
        replacement_refresh: String,
        username: std::sync::Mutex<String>,
        refresh_count: std::sync::atomic::AtomicUsize,
        invalid_grant: std::sync::atomic::AtomicBool,
        rotate_refresh: std::sync::atomic::AtomicBool,
        jmap_unavailable: std::sync::atomic::AtomicBool,
        jmap_forbidden: std::sync::atomic::AtomicBool,
        session_count: std::sync::atomic::AtomicUsize,
        hold_session: std::sync::atomic::AtomicBool,
        session_entered: tokio::sync::Notify,
        release_session: tokio::sync::Notify,
    }

    async fn protocol_refresh(
        axum::extract::State(state): axum::extract::State<Arc<ProtocolState>>,
        axum::Form(form): axum::Form<std::collections::HashMap<String, String>>,
    ) -> (axum::http::StatusCode, axum::Json<serde_json::Value>) {
        use std::sync::atomic::Ordering;
        let previous = state.refresh_count.fetch_add(1, Ordering::SeqCst);
        let rotating = state.rotate_refresh.load(Ordering::SeqCst);
        let expected = if rotating && previous > 0 {
            &state.replacement_refresh
        } else {
            &state.refresh
        };
        if state.invalid_grant.load(Ordering::SeqCst)
            || form.get("refresh_token") != Some(expected)
            || form.get("grant_type").map(String::as_str) != Some("refresh_token")
        {
            return (
                axum::http::StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({"error":"invalid_grant"})),
            );
        }
        if rotating {
            return (
                axum::http::StatusCode::OK,
                axum::Json(serde_json::json!({
                    "access_token":state.replacement_access, "refresh_token":state.replacement_refresh,
                    "token_type":"Bearer", "expires_in":3600
                })),
            );
        }
        // Omission is native behavior: retaining the existing refresh token is required.
        (
            axum::http::StatusCode::OK,
            axum::Json(
                serde_json::json!({"access_token":state.access,"token_type":"Bearer","expires_in":3600}),
            ),
        )
    }

    async fn protocol_session(
        axum::extract::State(state): axum::extract::State<Arc<ProtocolState>>,
        headers: axum::http::HeaderMap,
    ) -> (axum::http::StatusCode, axum::Json<serde_json::Value>) {
        use std::sync::atomic::Ordering;
        state.session_count.fetch_add(1, Ordering::SeqCst);
        if state.hold_session.load(Ordering::SeqCst) {
            state.session_entered.notify_one();
            state.release_session.notified().await;
        }
        if state.jmap_unavailable.load(Ordering::SeqCst) {
            return (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                axum::Json(serde_json::json!({})),
            );
        }
        if state.jmap_forbidden.load(Ordering::SeqCst) {
            return (
                axum::http::StatusCode::FORBIDDEN,
                axum::Json(serde_json::json!({})),
            );
        }
        let access = if state.rotate_refresh.load(Ordering::SeqCst)
            && state.refresh_count.load(Ordering::SeqCst) > 0
        {
            &state.replacement_access
        } else {
            &state.access
        };
        if headers.get("authorization").and_then(|v| v.to_str().ok())
            != Some(format!("Bearer {access}").as_str())
        {
            return (
                axum::http::StatusCode::UNAUTHORIZED,
                axum::Json(serde_json::json!({})),
            );
        }
        let mail = crate::jmap::MAIL;
        let username = state.username.lock().unwrap().clone();
        (
            axum::http::StatusCode::OK,
            axum::Json(serde_json::json!({
                "username":username, "capabilities":{mail:{}},
                "primaryAccounts":{mail:"a"}, "accounts":{"a":{"isPersonal":true,"accountCapabilities":{mail:{}}}},
                "apiUrl":"/jmap/", "downloadUrl":"/jmap/download/{accountId}/{blobId}/{name}?type={type}",
                "uploadUrl":"/jmap/upload/{accountId}/"
            })),
        )
    }

    struct ProtocolFixture {
        auth: AuthenticationFixture,
        state: UserState,
        protocol: Arc<ProtocolState>,
        server: tokio::task::JoinHandle<()>,
    }

    impl ProtocolFixture {
        async fn new(db: PgPool) -> Self {
            let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
                .await
                .unwrap();
            let address = listener.local_addr().unwrap();
            let origin: Url = format!("http://{address}").parse().unwrap();
            let protocol = Arc::new(ProtocolState {
                access: random_token(),
                refresh: random_token(),
                replacement_access: random_token(),
                replacement_refresh: random_token(),
                username: std::sync::Mutex::new("test@example.com".into()),
                refresh_count: std::sync::atomic::AtomicUsize::new(0),
                invalid_grant: std::sync::atomic::AtomicBool::new(false),
                rotate_refresh: std::sync::atomic::AtomicBool::new(false),
                jmap_unavailable: std::sync::atomic::AtomicBool::new(false),
                jmap_forbidden: std::sync::atomic::AtomicBool::new(false),
                session_count: std::sync::atomic::AtomicUsize::new(0),
                hold_session: std::sync::atomic::AtomicBool::new(false),
                session_entered: tokio::sync::Notify::new(),
                release_session: tokio::sync::Notify::new(),
            });
            let router = axum::Router::new()
                .route("/auth/token", axum::routing::post(protocol_refresh))
                .route("/jmap/session", axum::routing::get(protocol_session))
                .with_state(protocol.clone());
            let server = tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            });
            let mut auth = AuthenticationFixture::new();
            // Only the fixture's explicitly injected metadata uses local HTTP. Production discovery requires HTTPS.
            let mut metadata = auth.auth.metadata.take().unwrap();
            metadata.token_endpoint = origin.join("/auth/token").unwrap();
            auth.auth
                .metadata
                .set(metadata)
                .unwrap_or_else(|_| panic!("set fixture metadata"));
            let upstream = crate::config::JmapSettings {
                base_url: origin,
                connect_to: None,
            };
            let state = UserState {
                db,
                settings: crate::config::UserSettings {
                    rules: crate::config::RulesSettings::default(),
                    server: crate::config::SurfaceSettings {
                        bind: address,
                        public_origin: "https://example.org".parse().unwrap(),
                        static_dir: None,
                        trusted_proxies: vec![],
                    },
                    upstream: upstream.clone(),
                    auth: None,
                },
                jmap: crate::jmap::JmapTransport::for_test_http(&upstream).unwrap(),
                auth: None,
            };
            Self {
                auth,
                state,
                protocol,
                server,
            }
        }

        async fn insert(&self, expires_at: DateTime<Utc>) -> String {
            let issuer = self.auth.auth.metadata().await.unwrap().issuer.as_str();
            self.insert_with_issuer(expires_at, issuer).await
        }

        async fn insert_with_issuer(&self, expires_at: DateTime<Utc>, issuer: &str) -> String {
            let binding = self
                .state
                .jmap
                .bind(&self.protocol.access)
                .await
                .unwrap()
                .account_binding()
                .clone();
            let token = random_token();
            let record = hash(&token);
            let tokens = Tokens {
                access_token: self.protocol.access.clone(),
                refresh_token: Some(self.protocol.refresh.clone()),
                expires_at,
            };
            let ciphertext = self
                .auth
                .auth
                .store
                .seal(
                    &EnvelopeContext::Session {
                        issuer,
                        subject: "test",
                        session: &record,
                    },
                    &tokens,
                )
                .unwrap();
            sqlx::query("INSERT INTO mail_sessions (token_hash,csrf_token,issuer,subject,display_name,account_binding,token_ciphertext,key_id,absolute_expires_at,idle_expires_at) VALUES ($1,$2,$3,'test','Test',$4,$5,'test',now()+interval '1 hour',now()+interval '10 minutes')")
                .bind(record).bind(random_token()).bind(issuer).bind(Json(binding)).bind(ciphertext).execute(&self.state.db).await.unwrap();
            token
        }

        async fn resolve(&self, token: &str) -> AppResult<User> {
            let session = self
                .auth
                .auth
                .authenticate_local(&self.state, token, None, false, String::new())
                .await?;
            self.auth.auth.resolve(&self.state, session).await
        }

        fn route_state(&mut self, cold_metadata: bool) -> Arc<UserState> {
            let replacement = UserAuth::new(
                &self.auth.auth.settings,
                &self.state.settings.server.public_origin,
            )
            .unwrap();
            let mut auth = std::mem::replace(&mut self.auth.auth, replacement);
            if cold_metadata {
                auth.metadata = tokio::sync::OnceCell::new();
            }
            Arc::new(UserState {
                db: self.state.db.clone(),
                settings: self.state.settings.clone(),
                jmap: self.state.jmap.clone(),
                auth: Some(auth),
            })
        }

        async fn csrf(&self, token: &str) -> String {
            sqlx::query_scalar("SELECT csrf_token FROM mail_sessions WHERE token_hash=$1")
                .bind(hash(token))
                .fetch_one(&self.state.db)
                .await
                .unwrap()
        }

        async fn credential_snapshot(
            &self,
            token: &str,
        ) -> (Vec<u8>, String, DateTime<Utc>, DateTime<Utc>) {
            sqlx::query_as("SELECT token_ciphertext,key_id,absolute_expires_at,idle_expires_at FROM mail_sessions WHERE token_hash=$1")
                .bind(hash(token)).fetch_one(&self.state.db).await.unwrap()
        }

        async fn has_session(&self, token: &str) -> bool {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mail_sessions WHERE token_hash=$1)")
                .bind(hash(token))
                .fetch_one(&self.state.db)
                .await
                .unwrap()
        }
    }
    impl Drop for ProtocolFixture {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    async fn personal_get(
        state: Arc<UserState>,
        path: &str,
        token: Option<&str>,
    ) -> axum::response::Response {
        use tower::ServiceExt as _;
        let mut request = axum::http::Request::builder()
            .uri(path)
            .header("host", "example.org");
        if let Some(token) = token {
            request = request.header("cookie", format!("{SESSION_COOKIE}={token}"));
        }
        crate::app::user_router(state)
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap()
    }

    async fn local_profile(response: axum::response::Response) -> serde_json::Value {
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    #[tokio::test]
    async fn personal_security_local_session_me_survives_native_outage() {
        use std::sync::atomic::Ordering;

        let Some(db) = test_pool().await else {
            return;
        };
        let mut fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() + Duration::hours(1)).await;
        let native_calls = fixture.protocol.session_count.load(Ordering::SeqCst);
        fixture
            .protocol
            .jmap_unavailable
            .store(true, Ordering::SeqCst);
        let state = fixture.route_state(false);
        let response = personal_get(state, "/api/v1/auth/me", Some(&token)).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            fixture.protocol.session_count.load(Ordering::SeqCst),
            native_calls
        );
        assert_eq!(fixture.protocol.refresh_count.load(Ordering::SeqCst), 0);
        erase_session(&fixture.state.db, &token).await.unwrap();
    }

    #[tokio::test]
    async fn personal_security_local_session_me_cold_read_preserves_credentials_and_allows_logout()
    {
        use std::sync::atomic::Ordering;
        let Some(db) = test_pool().await else {
            return;
        };
        let mut fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() - Duration::hours(1)).await;
        let other_token = fixture.insert(Utc::now() + Duration::hours(1)).await;
        let csrf = fixture.csrf(&token).await;
        let before = fixture.credential_snapshot(&token).await;
        let calls = fixture.protocol.session_count.load(Ordering::SeqCst);
        fixture
            .protocol
            .jmap_unavailable
            .store(true, Ordering::SeqCst);
        *fixture.protocol.username.lock().unwrap() = "changed@example.com".into();
        let state = fixture.route_state(true);
        let response = personal_get(state.clone(), "/api/v1/auth/me", Some(&token)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get("set-cookie").is_none());
        let profile = local_profile(response).await;
        assert_eq!(profile["issuer"], "https://example.com/");
        assert_eq!(profile["subject"], "test");
        assert_eq!(profile["username"], "test@example.com");
        assert_eq!(profile["name"], "Test");
        assert!(
            profile["csrf_token"].as_str() == Some(csrf.as_str()),
            "CSRF must come from the local session row"
        );
        assert!(
            fixture.credential_snapshot(&token).await == before,
            "profile read changed credentials or expiry"
        );
        assert!(state.auth.as_ref().unwrap().metadata.get().is_none());
        let audit_start: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(id),0) FROM audit_log")
            .fetch_one(&fixture.state.db)
            .await
            .unwrap();
        let logged_out = tokio::time::timeout(
            StdDuration::from_secs(5),
            logout_request(state, Some(&token), Some(&csrf)),
        )
        .await
        .expect("profile read retained the local row lock");
        assert_eq!(logged_out.status(), StatusCode::NO_CONTENT);
        let cleared = Cookie::parse(
            logged_out
                .headers()
                .get("set-cookie")
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
        )
        .unwrap();
        assert_eq!(cleared.name(), SESSION_COOKIE);
        assert_eq!(cleared.value().len(), 0);
        assert_eq!(cleared.max_age(), Some(cookie::time::Duration::ZERO));
        assert_eq!(cleared.secure(), Some(true));
        assert_eq!(cleared.http_only(), Some(true));
        assert_eq!(cleared.same_site(), Some(SameSite::Lax));
        assert_eq!(cleared.path(), Some("/"));
        assert_eq!(cleared.domain(), None);
        assert!(!fixture.has_session(&token).await);
        assert!(fixture.has_session(&other_token).await);
        let audited: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM audit_log WHERE id>$1 AND action='mail.auth.logout' AND actor='test@example.com' AND target='test' AND outcome='ok')")
            .bind(audit_start).fetch_one(&fixture.state.db).await.unwrap();
        assert!(audited, "local logout must be audited");
        assert_eq!(fixture.protocol.session_count.load(Ordering::SeqCst), calls);
        assert_eq!(fixture.protocol.refresh_count.load(Ordering::SeqCst), 0);
        erase_session(&fixture.state.db, &other_token)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn personal_security_local_session_me_rejects_invalid_local_credentials() {
        use std::sync::atomic::Ordering;
        let Some(db) = test_pool().await else {
            return;
        };
        let cases = LOGOUT_REJECTIONS.into_iter()
            .filter(|(case, _, _)| matches!(*case, "missing-cookie" | "absolute-expired" | "idle-expired" | "issuer-mismatch" | "subject-swap" | "key-mismatch" | "ciphertext-swap"))
            .map(|(case, change, _)| (case, change))
            .chain([
                ("unknown-cookie", None),
                ("malformed-cookie", None),
                ("unconfigured", None),
                ("corrupt-envelope", Some("UPDATE mail_sessions SET token_ciphertext=decode('00','hex') WHERE token_hash=$1")),
            ]);
        for (case, change) in cases {
            let mut fixture = ProtocolFixture::new(db.clone()).await;
            let issuer = if case == "issuer-mismatch" {
                "https://other.example.com"
            } else {
                "https://example.com/"
            };
            let token = fixture
                .insert_with_issuer(Utc::now() + Duration::hours(1), issuer)
                .await;
            let other_token = fixture.insert(Utc::now() + Duration::hours(1)).await;
            if let Some(change) = change {
                sqlx::query(change)
                    .bind(hash(&token))
                    .execute(&fixture.state.db)
                    .await
                    .unwrap_or_else(|_| panic!("local session fixture update failed: {case}"));
            }
            if case == "ciphertext-swap" {
                sqlx::query("UPDATE mail_sessions SET token_ciphertext=(SELECT token_ciphertext FROM mail_sessions WHERE token_hash=$2) WHERE token_hash=$1")
                    .bind(hash(&token)).bind(hash(&other_token)).execute(&fixture.state.db).await
                    .unwrap_or_else(|_| panic!("local session fixture update failed: {case}"));
            }
            let calls = fixture.protocol.session_count.load(Ordering::SeqCst);
            let mut state = fixture.route_state(true);
            if case == "unconfigured" {
                Arc::get_mut(&mut state).unwrap().auth = None;
            }
            let unknown = random_token();
            let cookie = match case {
                "missing-cookie" => None,
                "unknown-cookie" => Some(unknown.as_str()),
                "malformed-cookie" => Some("malformed"),
                _ => Some(token.as_str()),
            };
            let response = personal_get(state.clone(), "/api/v1/auth/me", cookie).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{case}");
            assert!(response.headers().get("set-cookie").is_none(), "{case}");
            if let Some(auth) = &state.auth {
                assert!(auth.metadata.get().is_none(), "{case}");
            }
            assert_eq!(
                fixture.protocol.session_count.load(Ordering::SeqCst),
                calls,
                "{case}"
            );
            assert_eq!(
                fixture.protocol.refresh_count.load(Ordering::SeqCst),
                0,
                "{case}"
            );
            assert!(fixture.has_session(&other_token).await, "{case}");
            erase_session(&fixture.state.db, &token).await.unwrap();
            erase_session(&fixture.state.db, &other_token)
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn personal_security_local_session_me_does_not_authorize_native_mail() {
        use std::sync::atomic::Ordering;
        let Some(db) = test_pool().await else {
            return;
        };
        for (forbidden, expected) in [
            (false, StatusCode::BAD_GATEWAY),
            (true, StatusCode::FORBIDDEN),
        ] {
            let mut fixture = ProtocolFixture::new(db.clone()).await;
            let token = fixture.insert(Utc::now() + Duration::hours(1)).await;
            let before = fixture.credential_snapshot(&token).await;
            let calls = fixture.protocol.session_count.load(Ordering::SeqCst);
            fixture
                .protocol
                .jmap_unavailable
                .store(!forbidden, Ordering::SeqCst);
            fixture
                .protocol
                .jmap_forbidden
                .store(forbidden, Ordering::SeqCst);
            let state = fixture.route_state(true);
            let local = personal_get(state.clone(), "/api/v1/auth/me", Some(&token)).await;
            assert_eq!(local.status(), StatusCode::OK);
            assert_eq!(fixture.protocol.session_count.load(Ordering::SeqCst), calls);
            let native = personal_get(state.clone(), "/api/v1/mail/folders", Some(&token)).await;
            assert_eq!(native.status(), expected);
            assert_eq!(
                fixture.protocol.session_count.load(Ordering::SeqCst),
                calls + 1
            );
            assert_eq!(fixture.protocol.refresh_count.load(Ordering::SeqCst), 0);
            assert!(state.auth.as_ref().unwrap().metadata.get().is_none());
            assert!(
                fixture.credential_snapshot(&token).await == before,
                "failed native grant changed credentials or expiry"
            );
            erase_session(&fixture.state.db, &token).await.unwrap();
        }
    }

    #[tokio::test]
    async fn personal_security_local_session_me_database_failure_is_not_unauthorized() {
        use std::sync::atomic::Ordering;
        let Some(db) = test_pool().await else {
            return;
        };
        let mut fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() + Duration::hours(1)).await;
        let calls = fixture.protocol.session_count.load(Ordering::SeqCst);
        let state = fixture.route_state(true);
        fixture.state.db.close().await;
        let response = personal_get(state, "/api/v1/auth/me", Some(&token)).await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(fixture.protocol.session_count.load(Ordering::SeqCst), calls);
        assert_eq!(fixture.protocol.refresh_count.load(Ordering::SeqCst), 0);
        let cleanup = test_pool().await.unwrap();
        erase_session(&cleanup, &token).await.unwrap();
    }

    async fn logout_request(
        state: Arc<UserState>,
        token: Option<&str>,
        csrf: Option<&str>,
    ) -> axum::response::Response {
        use tower::ServiceExt as _;
        let mut request = axum::http::Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/logout")
            .header("host", "example.org")
            .header("origin", "https://example.org");
        if let Some(token) = token {
            request = request.header("cookie", format!("{SESSION_COOKIE}={token}"));
        }
        if let Some(csrf) = csrf {
            request = request.header(CSRF_HEADER, csrf);
        }
        crate::app::user_router(state)
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn personal_security_logout_accepts_canonical_configured_issuer() {
        let Some(db) = test_pool().await else {
            return;
        };
        let mut fixture = ProtocolFixture::new(db).await;
        let token = fixture
            .insert_with_issuer(Utc::now() - Duration::hours(1), "https://example.com")
            .await;
        let csrf = fixture.csrf(&token).await;
        let state = fixture.route_state(true);
        let calls = fixture
            .protocol
            .session_count
            .load(std::sync::atomic::Ordering::SeqCst);
        let response = logout_request(state.clone(), Some(&token), Some(&csrf)).await;
        assert_eq!(response.status(), axum::http::StatusCode::NO_CONTENT);
        assert!(!fixture.has_session(&token).await);
        assert!(state.auth.as_ref().unwrap().metadata.get().is_none());
        assert_eq!(
            fixture
                .protocol
                .session_count
                .load(std::sync::atomic::Ordering::SeqCst),
            calls
        );
        assert_eq!(
            fixture
                .protocol
                .refresh_count
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }

    const LOGOUT_REJECTIONS: [(&str, Option<&str>, StatusCode); 10] = [
        ("missing-cookie", None, StatusCode::UNAUTHORIZED),
        ("missing-csrf", None, StatusCode::FORBIDDEN),
        ("wrong-csrf", None, StatusCode::FORBIDDEN),
        ("other-cookie", None, StatusCode::FORBIDDEN),
        (
            "absolute-expired",
            Some(
                "UPDATE mail_sessions SET created_at=now()-interval '1 hour', absolute_expires_at=now()-interval '1 second', idle_expires_at=now()-interval '2 seconds' WHERE token_hash=$1",
            ),
            StatusCode::UNAUTHORIZED,
        ),
        (
            "idle-expired",
            Some(
                "UPDATE mail_sessions SET created_at=now()-interval '1 hour', idle_expires_at=now()-interval '1 second' WHERE token_hash=$1",
            ),
            StatusCode::UNAUTHORIZED,
        ),
        ("issuer-mismatch", None, StatusCode::UNAUTHORIZED),
        (
            "subject-swap",
            Some("UPDATE mail_sessions SET subject='changed' WHERE token_hash=$1"),
            StatusCode::UNAUTHORIZED,
        ),
        (
            "key-mismatch",
            Some("UPDATE mail_sessions SET key_id='unknown' WHERE token_hash=$1"),
            StatusCode::UNAUTHORIZED,
        ),
        ("ciphertext-swap", None, StatusCode::UNAUTHORIZED),
    ];

    #[tokio::test]
    async fn personal_security_logout_rejects_invalid_local_credentials() {
        let Some(db) = test_pool().await else {
            return;
        };
        for (case, change, expected) in LOGOUT_REJECTIONS {
            let mut fixture = ProtocolFixture::new(db.clone()).await;
            let issuer = if case == "issuer-mismatch" {
                "https://other.example.com"
            } else {
                "https://example.com/"
            };
            let token = fixture
                .insert_with_issuer(Utc::now() - Duration::hours(1), issuer)
                .await;
            let other_token = fixture.insert(Utc::now() + Duration::hours(1)).await;
            let csrf = fixture.csrf(&token).await;
            if let Some(change) = change {
                sqlx::query(change)
                    .bind(hash(&token))
                    .execute(&fixture.state.db)
                    .await
                    // Database row details contain credentials; report only the fixture case.
                    .unwrap_or_else(|_| panic!("local session fixture update failed: {case}"));
            }
            if case == "ciphertext-swap" {
                sqlx::query("UPDATE mail_sessions SET token_ciphertext=(SELECT token_ciphertext FROM mail_sessions WHERE token_hash=$2) WHERE token_hash=$1")
                    .bind(hash(&token)).bind(hash(&other_token)).execute(&fixture.state.db).await.unwrap();
            }
            let calls = fixture
                .protocol
                .session_count
                .load(std::sync::atomic::Ordering::SeqCst);
            let state = fixture.route_state(true);
            let cookie = match case {
                "missing-cookie" => None,
                "other-cookie" => Some(other_token.as_str()),
                _ => Some(token.as_str()),
            };
            let csrf = match case {
                "missing-csrf" => None,
                "wrong-csrf" => Some("incorrect"),
                _ => Some(csrf.as_str()),
            };
            let response = logout_request(state.clone(), cookie, csrf).await;
            assert_eq!(response.status(), expected, "{case}");
            assert!(response.headers().get("set-cookie").is_none(), "{case}");
            // Concurrent sign-in maintenance may legitimately remove already-expired rows.
            if !matches!(case, "absolute-expired" | "idle-expired") {
                assert!(fixture.has_session(&token).await, "{case}");
            }
            assert!(fixture.has_session(&other_token).await, "{case}");
            assert!(
                state.auth.as_ref().unwrap().metadata.get().is_none(),
                "{case}"
            );
            assert_eq!(
                fixture
                    .protocol
                    .session_count
                    .load(std::sync::atomic::Ordering::SeqCst),
                calls,
                "{case}"
            );
            assert_eq!(
                fixture
                    .protocol
                    .refresh_count
                    .load(std::sync::atomic::Ordering::SeqCst),
                0,
                "{case}"
            );
            erase_session(&fixture.state.db, &token).await.unwrap();
            erase_session(&fixture.state.db, &other_token)
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn personal_security_logout_wins_over_inflight_native_resolution() {
        use axum::{
            body::Body,
            http::{Request, StatusCode},
        };
        use std::sync::atomic::Ordering;
        use tower::ServiceExt as _;
        let Some(db) = test_pool().await else {
            return;
        };
        let mut fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() + Duration::hours(1)).await;
        let csrf = fixture.csrf(&token).await;
        let state = fixture.route_state(true);
        fixture.protocol.hold_session.store(true, Ordering::SeqCst);
        let request = Request::builder()
            .uri("/api/v1/mail/folders")
            .header("host", "example.org")
            .header("cookie", format!("{SESSION_COOKIE}={token}"))
            .body(Body::empty())
            .unwrap();
        let router = crate::app::user_router(state.clone());
        let resolving = tokio::spawn(async move { router.oneshot(request).await.unwrap() });
        tokio::time::timeout(
            StdDuration::from_secs(5),
            fixture.protocol.session_entered.notified(),
        )
        .await
        .expect("ordinary resolution did not reach native JMAP");
        let logged_out = tokio::time::timeout(
            StdDuration::from_secs(5),
            logout_request(state, Some(&token), Some(&csrf)),
        )
        .await;
        fixture.protocol.release_session.notify_one();
        let logged_out = logged_out.expect("logout waited for native grant resolution");
        assert_eq!(logged_out.status(), StatusCode::NO_CONTENT);
        let resolved = tokio::time::timeout(StdDuration::from_secs(5), resolving)
            .await
            .expect("ordinary resolution did not finish")
            .unwrap();
        assert_eq!(resolved.status(), StatusCode::UNAUTHORIZED);
        assert!(!fixture.has_session(&token).await);
        assert_eq!(fixture.protocol.refresh_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn personal_security_logout_erases_session_during_native_outage() {
        let Some(db) = test_pool().await else {
            return;
        };
        let mut fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() - Duration::hours(1)).await;
        let other_token = fixture.insert(Utc::now() + Duration::hours(1)).await;
        let csrf = fixture.csrf(&token).await;
        let audit_start: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(id),0) FROM audit_log")
            .fetch_one(&fixture.state.db)
            .await
            .unwrap();
        let session_count = fixture
            .protocol
            .session_count
            .load(std::sync::atomic::Ordering::SeqCst);
        let state = fixture.route_state(true);
        assert!(state.auth.as_ref().unwrap().metadata.get().is_none());
        fixture.server.abort();
        assert!((&mut fixture.server).await.unwrap_err().is_cancelled());

        let response = logout_request(state.clone(), Some(&token), Some(&csrf)).await;

        assert_eq!(response.status(), axum::http::StatusCode::NO_CONTENT);
        let cleared = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(|value| Cookie::parse(value.to_owned()).ok())
            .find(|cookie| cookie.name() == SESSION_COOKIE)
            .expect("logout must clear the personal session cookie");
        assert_eq!(cleared.value().len(), 0);
        assert_eq!(cleared.max_age(), Some(cookie::time::Duration::ZERO));
        assert_eq!(cleared.path(), Some("/"));
        assert_eq!(cleared.secure(), Some(true));
        assert_eq!(cleared.http_only(), Some(true));
        assert_eq!(cleared.domain(), None);
        assert_eq!(cleared.same_site(), Some(SameSite::Lax));
        assert!(!fixture.has_session(&token).await);
        assert!(fixture.has_session(&other_token).await);
        let audited: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM audit_log WHERE id>$1 AND action='mail.auth.logout' AND target='test' AND actor='test@example.com' AND actor_name='Test' AND outcome='ok' AND details->>'issuer'=$2)",
        )
        .bind(audit_start)
        .bind(fixture.auth.auth.settings.issuer_url.as_str())
        .fetch_one(&fixture.state.db)
        .await
        .unwrap();
        assert!(audited, "logout must record a successful audit outcome");
        assert!(state.auth.as_ref().unwrap().metadata.get().is_none());
        assert_eq!(
            fixture
                .protocol
                .session_count
                .load(std::sync::atomic::Ordering::SeqCst),
            session_count
        );
        assert_eq!(
            fixture
                .protocol
                .refresh_count
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        erase_session(&fixture.state.db, &other_token)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn concurrent_refresh_is_serialized_and_retains_omitted_refresh_token() {
        let Some(db) = test_pool().await else {
            return;
        };
        let fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() - Duration::seconds(1)).await;
        let (first, second) = tokio::join!(fixture.resolve(&token), fixture.resolve(&token));
        assert!(first.is_ok());
        assert!(second.is_ok());
        assert_eq!(
            fixture
                .protocol
                .refresh_count
                .load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        let row: SessionRow = sqlx::query_as("SELECT issuer,subject,display_name,csrf_token,account_binding,token_ciphertext,key_id FROM mail_sessions WHERE token_hash=$1")
            .bind(hash(&token)).fetch_one(&fixture.state.db).await.unwrap();
        let tokens: Tokens = fixture
            .auth
            .auth
            .store
            .open(
                &EnvelopeContext::Session {
                    issuer: &row.issuer,
                    subject: &row.subject,
                    session: &hash(&token),
                },
                &row.key_id,
                &row.token_ciphertext,
            )
            .unwrap();
        assert_eq!(
            tokens.refresh_token.as_deref(),
            Some(fixture.protocol.refresh.as_str())
        );
        erase_session(&fixture.state.db, &token).await.unwrap();
    }

    #[tokio::test]
    async fn rotating_refresh_survives_jmap_outage_without_reusing_old_credentials() {
        use std::sync::atomic::Ordering;
        let Some(db) = test_pool().await else {
            return;
        };
        let fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() - Duration::seconds(1)).await;
        let before: (DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
            "SELECT absolute_expires_at,idle_expires_at FROM mail_sessions WHERE token_hash=$1",
        )
        .bind(hash(&token))
        .fetch_one(&fixture.state.db)
        .await
        .unwrap();
        fixture
            .protocol
            .rotate_refresh
            .store(true, Ordering::SeqCst);
        fixture
            .protocol
            .jmap_unavailable
            .store(true, Ordering::SeqCst);
        let (first, second) = tokio::join!(fixture.resolve(&token), fixture.resolve(&token));
        assert!(matches!(first, Err(AppError::Upstream(_))));
        assert!(matches!(second, Err(AppError::Upstream(_))));
        assert_eq!(fixture.protocol.refresh_count.load(Ordering::SeqCst), 1);
        let row: SessionRow = sqlx::query_as("SELECT issuer,subject,display_name,csrf_token,account_binding,token_ciphertext,key_id FROM mail_sessions WHERE token_hash=$1")
            .bind(hash(&token)).fetch_one(&fixture.state.db).await.unwrap();
        let saved: Tokens = fixture
            .auth
            .auth
            .store
            .open(
                &EnvelopeContext::Session {
                    issuer: &row.issuer,
                    subject: &row.subject,
                    session: &hash(&token),
                },
                &row.key_id,
                &row.token_ciphertext,
            )
            .unwrap();
        // Assertions deliberately do not print credential values on failure.
        let access_matches = saved.access_token == fixture.protocol.replacement_access;
        let refresh_matches =
            saved.refresh_token.as_deref() == Some(fixture.protocol.replacement_refresh.as_str());
        assert!(
            access_matches,
            "renewed access credential was not persisted"
        );
        assert!(
            refresh_matches,
            "renewed refresh credential was not persisted"
        );
        assert!(saved.expires_at > Utc::now() + Duration::seconds(30));
        let during_outage: (DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
            "SELECT absolute_expires_at,idle_expires_at FROM mail_sessions WHERE token_hash=$1",
        )
        .bind(hash(&token))
        .fetch_one(&fixture.state.db)
        .await
        .unwrap();
        assert_eq!(before, during_outage);
        fixture
            .protocol
            .jmap_unavailable
            .store(false, Ordering::SeqCst);
        let resumed = fixture.resolve(&token).await.unwrap();
        assert_eq!(resumed.jmap.account_binding(), &row.account_binding.0);
        assert_eq!(fixture.protocol.refresh_count.load(Ordering::SeqCst), 1);
        erase_session(&fixture.state.db, &token).await.unwrap();
    }

    #[tokio::test]
    async fn changed_native_binding_denies_and_erases_session() {
        let Some(db) = test_pool().await else {
            return;
        };
        let fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() + Duration::hours(1)).await;
        *fixture.protocol.username.lock().unwrap() = "changed@example.com".into();
        assert!(matches!(
            fixture.resolve(&token).await,
            Err(AppError::Unauthorized)
        ));
        assert!(!fixture.has_session(&token).await);
    }

    #[tokio::test]
    async fn persisted_subject_swap_cannot_relabel_authenticated_credentials() {
        let Some(db) = test_pool().await else {
            return;
        };
        let fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() + Duration::hours(1)).await;
        sqlx::query("UPDATE mail_sessions SET subject='changed' WHERE token_hash=$1")
            .bind(hash(&token))
            .execute(&fixture.state.db)
            .await
            .unwrap();
        assert!(matches!(
            fixture.resolve(&token).await,
            Err(AppError::Unauthorized)
        ));
        assert_eq!(
            fixture
                .protocol
                .refresh_count
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        erase_session(&fixture.state.db, &token).await.unwrap();
    }

    #[tokio::test]
    async fn invalid_grant_erases_credentials_and_second_request_cannot_refresh() {
        let Some(db) = test_pool().await else {
            return;
        };
        let fixture = ProtocolFixture::new(db).await;
        let token = fixture.insert(Utc::now() - Duration::seconds(1)).await;
        fixture
            .protocol
            .invalid_grant
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let (first, second) = tokio::join!(fixture.resolve(&token), fixture.resolve(&token));
        assert!(matches!(first, Err(AppError::Unauthorized)));
        assert!(matches!(second, Err(AppError::Unauthorized)));
        assert!(!fixture.has_session(&token).await);
        assert_eq!(
            fixture
                .protocol
                .refresh_count
                .load(std::sync::atomic::Ordering::SeqCst),
            1
        );
    }
}
