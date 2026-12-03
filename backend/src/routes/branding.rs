//! The panel's own branding: product name, short logo text, light and dark colours and
//! the favicon.
//!
//! Starmin's own look is a single database row (migration `0004_branding.sql`), not
//! deployment configuration: an administrator changes it in the panel, the change is
//! audited and survives a restart. Reading is deliberately public — the document title,
//! the favicon and the sign-in page are styled before anyone signs in — and reveals
//! nothing but the operator's own choices. Every write requires
//! [`Capability::ManageBranding`] and is recorded by [`audit::run`].
//!
//! A reset writes the built-in defaults back into the same row; there is no separate
//! "unset" state, so a read never has to guess between an override and a default.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::{get, put};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use utoipa::{OpenApi, ToSchema};

use crate::app::{AdminState, UserState};
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::branding;
use crate::error::{AppError, AppResult};

/// An uploaded favicon's raw bytes. A dedicated extractor keeps the binary body out of
/// utoipa's schema derivation, which would otherwise demand `ToSchema` from `Bytes`.
pub(crate) struct RawBody(pub(crate) axum::body::Bytes);

impl<S> axum::extract::FromRequest<S> for RawBody
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(
        request: axum::extract::Request,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        axum::body::Bytes::from_request(request, state)
            .await
            .map(Self)
            .map_err(|_| {
                AppError::invalid(
                    "branding.favicon_body",
                    "The request body could not be read.",
                )
            })
    }
}

impl utoipa::PartialSchema for RawBody {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::schema::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::String)
            .format(Some(utoipa::openapi::schema::SchemaFormat::KnownFormat(
                utoipa::openapi::schema::KnownFormat::Binary,
            )))
            .into()
    }
}

impl utoipa::ToSchema for RawBody {
    fn name() -> std::borrow::Cow<'static, str> {
        "BrandingFaviconUpload".into()
    }
}

/// Longest product name and logo text; the sidebar and the browser tab are narrow.
const MAX_NAME_LEN: usize = 40;

/// Built-in default colours, expressed in the same `#rrggbb` space the API accepts and
/// converted to CSS tokens on the way out.
const DEFAULT_PRODUCT_NAME: &str = "Starmin";
const DEFAULT_LIGHT_PRIMARY: &str = "#4f46e5";
const DEFAULT_LIGHT_ACCENT: &str = "#0d9488";
const DEFAULT_DARK_PRIMARY: &str = "#818cf8";
const DEFAULT_DARK_ACCENT: &str = "#2dd4bf";

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/branding", get(branding_get))
        .route("/branding/settings", get(branding_settings))
        .route("/branding", put(branding_put))
        .route("/branding/favicon", get(branding_favicon))
        .route("/branding/favicon", put(branding_favicon_put))
        .route(
            "/branding/favicon",
            axum::routing::delete(branding_favicon_delete),
        )
        .route("/branding/reset", put(branding_reset))
        .layer(axum::extract::DefaultBodyLimit::max(
            branding::MAX_FAVICON_BYTES,
        ))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        branding_get,
        branding_settings,
        branding_put,
        branding_reset,
        branding_favicon,
        branding_favicon_put,
        branding_favicon_delete
    ),
    components(schemas(Branding, BrandingDocument, BrandingSettings, ThemeColours))
)]
pub(crate) struct Api;

/// What the panel renders with: the product name, the short logo text and the two
/// colour themes, each colour already a CSS-ready literal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub(crate) struct BrandingDocument {
    pub(crate) product_name: String,
    pub(crate) logo_text: String,
    /// Colours applied under the light theme.
    pub(crate) light: ThemeColours,
    /// Colours applied under the dark theme.
    pub(crate) dark: ThemeColours,
    /// Content fingerprint for a custom favicon, also visible before sign-in.
    pub(crate) favicon_version: Option<String>,
}

/// The two panel accents that carry a brand colour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub(crate) struct ThemeColours {
    pub(crate) primary: String,
    pub(crate) accent: String,
}

/// A branding row as it is read from and written to the database.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct BrandingRow {
    product_name: String,
    logo_text: String,
    light_primary: String,
    light_accent: String,
    dark_primary: String,
    dark_accent: String,
    favicon: Option<Vec<u8>>,
}

impl BrandingRow {
    fn defaults() -> Self {
        Self {
            product_name: DEFAULT_PRODUCT_NAME.to_owned(),
            logo_text: DEFAULT_PRODUCT_NAME.to_owned(),
            light_primary: DEFAULT_LIGHT_PRIMARY.to_owned(),
            light_accent: DEFAULT_LIGHT_ACCENT.to_owned(),
            dark_primary: DEFAULT_DARK_PRIMARY.to_owned(),
            dark_accent: DEFAULT_DARK_ACCENT.to_owned(),
            favicon: None,
        }
    }

    fn document(&self) -> BrandingDocument {
        BrandingDocument {
            product_name: self.product_name.clone(),
            logo_text: self.logo_text.clone(),
            light: ThemeColours {
                primary: self.light_primary.clone(),
                accent: self.light_accent.clone(),
            },
            dark: ThemeColours {
                primary: self.dark_primary.clone(),
                accent: self.dark_accent.clone(),
            },
            favicon_version: self
                .favicon
                .as_ref()
                .map(|bytes| hex::encode(Sha256::digest(bytes))),
        }
    }
}

/// The admin-facing shape: the stored values plus the defaults a reset would restore.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Branding {
    pub(crate) settings: BrandingSettings,
    /// The built-in values, for the reset preview.
    pub(crate) defaults: BrandingSettings,
}

/// Writable branding values. The favicon is uploaded separately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub(crate) struct BrandingSettings {
    pub(crate) product_name: String,
    pub(crate) logo_text: String,
    pub(crate) light_primary: String,
    pub(crate) light_accent: String,
    pub(crate) dark_primary: String,
    pub(crate) dark_accent: String,
}

impl From<&BrandingRow> for BrandingSettings {
    fn from(row: &BrandingRow) -> Self {
        Self {
            product_name: row.product_name.clone(),
            logo_text: row.logo_text.clone(),
            light_primary: row.light_primary.clone(),
            light_accent: row.light_accent.clone(),
            dark_primary: row.dark_primary.clone(),
            dark_accent: row.dark_accent.clone(),
        }
    }
}

const SELECT: &str = "SELECT product_name, logo_text, light_primary, light_accent, \
     dark_primary, dark_accent, favicon FROM branding WHERE id = 1";

async fn load(db: &sqlx::PgPool) -> AppResult<BrandingRow> {
    sqlx::query_as::<_, BrandingRow>(SELECT)
        .fetch_one(db)
        .await
        .map_err(AppError::from)
}

/// Public branding for the shell and sign-in page; it contains no administrative state.
#[utoipa::path(get, path = "/api/v1/branding", tag = "branding",
    responses((status = 200, body = BrandingDocument)))]
pub(crate) async fn branding_get(
    State(state): State<Arc<AdminState>>,
) -> AppResult<Json<BrandingDocument>> {
    let row = load(&state.db).await?;
    Ok(Json(row.document()))
}

/// The same public document on the personal listener: the webmail shell and its sign-in page
/// carry the operator's brand exactly like the panel does. Only the two public reads exist
/// here — every write stays on the administrative surface.
pub(crate) fn user_router() -> Router<Arc<UserState>> {
    Router::new()
        .route("/branding", get(user_branding_get))
        .route("/branding/favicon", get(user_branding_favicon))
}

#[derive(OpenApi)]
#[openapi(
    paths(user_branding_get, user_branding_favicon),
    components(schemas(BrandingDocument, ThemeColours))
)]
pub(crate) struct UserApi;

#[utoipa::path(get, path = "/api/v1/branding", tag = "branding",
    responses((status = 200, body = BrandingDocument)))]
async fn user_branding_get(
    State(state): State<Arc<UserState>>,
) -> AppResult<Json<BrandingDocument>> {
    let row = load(&state.db).await?;
    Ok(Json(row.document()))
}

#[utoipa::path(get, path = "/api/v1/branding/favicon", tag = "branding",
    responses((status = 200, body = RawBody, content_type = "image/png"), (status = 404)))]
async fn user_branding_favicon(
    State(state): State<Arc<UserState>>,
) -> AppResult<axum::response::Response> {
    favicon_response(load(&state.db).await?)
}

/// The stored branding plus the defaults, for the administration form. Administrator only.
#[utoipa::path(get, path = "/api/v1/branding/settings", tag = "branding",
    responses((status = 200, body = Branding), (status = 403)))]
pub(crate) async fn branding_settings(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<Branding>> {
    op.require(Capability::ManageBranding)?;
    let row = load(&state.db).await?;
    Ok(Json(Branding {
        settings: BrandingSettings::from(&row),
        defaults: BrandingSettings::from(&BrandingRow::defaults()),
    }))
}

/// Public canonical PNG bytes for the shell and sign-in page, never uploaded documents.
#[utoipa::path(get, path = "/api/v1/branding/favicon", tag = "branding",
    responses((status = 200, body = RawBody, content_type = "image/png"), (status = 404)))]
pub(crate) async fn branding_favicon(
    State(state): State<Arc<AdminState>>,
) -> AppResult<axum::response::Response> {
    favicon_response(load(&state.db).await?)
}

/// The stored icon as a no-cache PNG response; `404` when only the built-in icon applies.
fn favicon_response(row: BrandingRow) -> AppResult<axum::response::Response> {
    let Some(bytes) = row.favicon else {
        return Err(AppError::NotFound("favicon"));
    };
    let mut response = axum::response::Response::new(axum::body::Body::from(bytes));
    let headers = response.headers_mut();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("image/png"),
    );
    headers.insert(
        axum::http::header::X_CONTENT_TYPE_OPTIONS,
        axum::http::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-cache"),
    );
    Ok(response)
}

/// Save names and colours without changing the independently uploaded icon.
#[utoipa::path(put, path = "/api/v1/branding", tag = "branding",
    request_body = BrandingSettings,
    responses((status = 200, body = Branding), (status = 400), (status = 403)))]
pub(crate) async fn branding_put(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Json(settings): Json<BrandingSettings>,
) -> AppResult<Json<Branding>> {
    op.require(Capability::ManageBranding)?;
    let settings = validate(&settings)?;
    let details = serde_json::to_value(&settings).map_err(AppError::internal)?;
    audit::run(
        &state.db,
        &op,
        "branding.update",
        "branding",
        details,
        async {
            sqlx::query(
                "UPDATE branding SET product_name = $1, logo_text = $2, light_primary = $3, \
                 light_accent = $4, dark_primary = $5, dark_accent = $6, updated_at = now(), \
                 updated_by = $7 WHERE id = 1",
            )
            .bind(&settings.product_name)
            .bind(&settings.logo_text)
            .bind(&settings.light_primary)
            .bind(&settings.light_accent)
            .bind(&settings.dark_primary)
            .bind(&settings.dark_accent)
            .bind(&op.login)
            .execute(&state.db)
            .await?;
            read_admin(&state).await.map(Json)
        },
    )
    .await
}

/// Restore the built-in look. Administrator only and audited; the favicon is cleared with
/// the rest so the default icon comes back.
#[utoipa::path(put, path = "/api/v1/branding/reset", tag = "branding",
    responses((status = 200, body = Branding), (status = 403)))]
pub(crate) async fn branding_reset(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<Branding>> {
    op.require(Capability::ManageBranding)?;
    audit::run(
        &state.db,
        &op,
        "branding.reset",
        "branding",
        serde_json::json!({}),
        async {
            let defaults = BrandingRow::defaults();
            sqlx::query(
                "UPDATE branding SET product_name = $1, logo_text = $2, light_primary = $3, \
                 light_accent = $4, dark_primary = $5, dark_accent = $6, favicon = NULL, \
                  updated_at = now(), updated_by = $7 WHERE id = 1",
            )
            .bind(&defaults.product_name)
            .bind(&defaults.logo_text)
            .bind(&defaults.light_primary)
            .bind(&defaults.light_accent)
            .bind(&defaults.dark_primary)
            .bind(&defaults.dark_accent)
            .bind(&op.login)
            .execute(&state.db)
            .await?;
            read_admin(&state).await.map(Json)
        },
    )
    .await
}

/// Upload a favicon. Administrator only and audited; the bytes are validated by their own
/// header before they are stored, so the media type always describes the stored file.
#[utoipa::path(put, path = "/api/v1/branding/favicon", tag = "branding",
    request_body(content((RawBody = "image/png"), (RawBody = "image/x-icon"), (RawBody = "image/vnd.microsoft.icon"))),
    responses((status = 200, body = Branding), (status = 400), (status = 403)))]
pub(crate) async fn branding_favicon_put(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    headers: axum::http::HeaderMap,
    RawBody(body): RawBody,
) -> AppResult<Json<Branding>> {
    op.require(Capability::ManageBranding)?;
    let declared = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let favicon = branding::validate(&declared, &body)?;
    audit::run(
        &state.db,
        &op,
        "branding.favicon.update",
        "branding",
        serde_json::json!({ "media_type": favicon.media_type, "bytes": favicon.bytes.len() }),
        async {
            sqlx::query(
                "UPDATE branding SET favicon = $1, updated_at = now(), \
                  updated_by = $2 WHERE id = 1",
            )
            .bind(&favicon.bytes)
            .bind(&op.login)
            .execute(&state.db)
            .await?;
            read_admin(&state).await.map(Json)
        },
    )
    .await
}

/// Clear the favicon and fall back to the built-in icon.
#[utoipa::path(delete, path = "/api/v1/branding/favicon", tag = "branding",
    responses((status = 200, body = Branding), (status = 403)))]
pub(crate) async fn branding_favicon_delete(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<Branding>> {
    op.require(Capability::ManageBranding)?;
    audit::run(
        &state.db,
        &op,
        "branding.favicon.clear",
        "branding",
        serde_json::json!({}),
        async {
            sqlx::query(
                "UPDATE branding SET favicon = NULL, \
                 updated_at = now(), updated_by = $1 WHERE id = 1",
            )
            .bind(&op.login)
            .execute(&state.db)
            .await?;
            read_admin(&state).await.map(Json)
        },
    )
    .await
}

async fn read_admin(state: &AdminState) -> AppResult<Branding> {
    let row = load(&state.db).await?;
    Ok(Branding {
        settings: BrandingSettings::from(&row),
        defaults: BrandingSettings::from(&BrandingRow::defaults()),
    })
}

fn validate(settings: &BrandingSettings) -> AppResult<BrandingSettings> {
    let name = settings.product_name.trim();
    let logo = settings.logo_text.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_LEN || name.chars().any(char::is_control)
    {
        return Err(AppError::invalid(
            "branding.product_name",
            format!("The product name must be 1 to {MAX_NAME_LEN} characters."),
        ));
    }
    if logo.is_empty() || logo.chars().count() > MAX_NAME_LEN || logo.chars().any(char::is_control)
    {
        return Err(AppError::invalid(
            "branding.logo_text",
            format!("The logo text must be 1 to {MAX_NAME_LEN} characters."),
        ));
    }
    let settings = BrandingSettings {
        product_name: name.to_owned(),
        logo_text: logo.to_owned(),
        light_primary: hex("branding.colour", &settings.light_primary)?,
        light_accent: hex("branding.colour", &settings.light_accent)?,
        dark_primary: hex("branding.colour", &settings.dark_primary)?,
        dark_accent: hex("branding.colour", &settings.dark_accent)?,
    };
    // Primary is also used for link text and focus rings, not just filled buttons.
    if contrast(&settings.light_primary, "#ffffff") < 4.5
        || contrast(&settings.dark_primary, "#262626") < 4.5
    {
        return Err(AppError::invalid(
            "branding.primary_contrast",
            "Choose a darker primary colour for light mode and a lighter primary colour for dark mode (minimum contrast 4.5:1).",
        ));
    }
    Ok(settings)
}

fn contrast(first: &str, second: &str) -> f64 {
    let luminance = |hex: &str| {
        [1, 3, 5]
            .into_iter()
            .zip([0.2126, 0.7152, 0.0722])
            .map(|(offset, weight)| {
                let value = f64::from(
                    u8::from_str_radix(&hex[offset..offset + 2], 16)
                        .expect("validated hexadecimal colour"),
                ) / 255.0;
                weight
                    * if value <= 0.04045 {
                        value / 12.92
                    } else {
                        ((value + 0.055) / 1.055).powf(2.4)
                    }
            })
            .sum::<f64>()
    };
    let a = luminance(first);
    let b = luminance(second);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Accept only a strict `#rrggbb` literal and return it lower-cased.
///
/// The value reaches a CSS custom property, so a permissive check (`red`, `url(...)`,
/// `#fff; background:…`) is not enough: the six-digit form is the only shape that cannot
/// carry a second declaration.
fn hex(code: &'static str, value: &str) -> AppResult<String> {
    let value = value.trim();
    let bytes = value.as_bytes();
    let valid =
        bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit);
    if !valid {
        return Err(AppError::invalid(
            code,
            "A colour must be a #rrggbb value, for example #6366f1.",
        ));
    }
    Ok(value.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> BrandingSettings {
        BrandingSettings::from(&BrandingRow::defaults())
    }

    #[test]
    fn validates_unicode_names_strict_colours_and_readable_primaries() {
        let mut settings = defaults();
        assert!(validate(&settings).is_ok());
        settings.logo_text = "  Example Mail 📬  ".to_owned();
        settings.light_accent = "#AB12CD".to_owned();
        let validated = validate(&settings).unwrap();
        assert_eq!(validated.logo_text, "Example Mail 📬");
        assert_eq!(validated.light_accent, "#ab12cd");
        settings.light_primary = "#ffffff".to_owned();
        assert_eq!(
            validate(&settings).unwrap_err().code(),
            "branding.primary_contrast"
        );
    }

    #[test]
    fn rejects_css_injection_controls_and_invalid_name_lengths() {
        for colour in ["red", "#fff", "#123456;display:none", "url(example.org)"] {
            let mut settings = defaults();
            settings.light_accent = colour.to_owned();
            assert_eq!(validate(&settings).unwrap_err().code(), "branding.colour");
        }
        for name in [String::new(), "x".repeat(41), "Example\nMail".to_owned()] {
            let mut settings = defaults();
            settings.product_name = name;
            assert_eq!(
                validate(&settings).unwrap_err().code(),
                "branding.product_name"
            );
        }
    }

    #[test]
    fn public_document_versions_uploaded_icon_without_permissions() {
        let mut row = BrandingRow::defaults();
        assert!(row.document().favicon_version.is_none());
        row.favicon = Some(vec![1, 2, 3]);
        let version = row.document().favicon_version.unwrap();
        assert_eq!(version.len(), 64);
        row.favicon = Some(vec![1, 2, 4]);
        assert_ne!(row.document().favicon_version.unwrap(), version);
    }

    fn test_state(db: sqlx::PgPool, scope: &str) -> Arc<AdminState> {
        let password_file = std::env::temp_dir().join(scope);
        std::fs::write(&password_file, "test-password").unwrap();
        let mut settings: crate::config::Settings = config::Config::builder()
            .add_source(config::File::from_str(
                include_str!("../../config/default.toml"),
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        settings.stalwart.password_file = password_file.clone();
        let stalwart = crate::stalwart::Stalwart::new(&settings.stalwart).unwrap();
        let metrics = crate::metrics::Metrics::new(
            &settings.stalwart.metrics,
            &settings.stalwart,
            stalwart.clone(),
        )
        .unwrap();
        let state = Arc::new(AdminState {
            settings,
            db,
            stalwart,
            metrics: Arc::new(metrics),
            directory: crate::directory::Directory::default(),
            local_admin: None,
            sso: None,
            login_limiter: crate::auth::local::LoginLimiter::default(),
        });
        std::fs::remove_file(password_file).unwrap();
        state
    }

    fn test_operator(scope: &str, role: crate::auth::Role) -> Operator {
        Operator {
            delegation: None,
            login: scope.to_owned(),
            name: "Example operator".to_owned(),
            user_id: 0,
            role,
            csrf_token: String::new(),
            ip: None,
        }
    }

    async fn assert_forbidden(state: &Arc<AdminState>, before: &BrandingSettings, scope: &str) {
        use crate::auth::Role;
        let operator = |role| test_operator(scope, role);
        for role in [
            Role::Observer,
            Role::Operator,
            Role::MailSupport,
            Role::ServerAdmin,
        ] {
            assert_eq!(
                branding_settings(State(state.clone()), operator(role))
                    .await
                    .unwrap_err()
                    .code(),
                "auth.forbidden"
            );
            assert_eq!(
                branding_put(State(state.clone()), operator(role), Json(before.clone()))
                    .await
                    .unwrap_err()
                    .code(),
                "auth.forbidden"
            );
            assert_eq!(
                branding_reset(State(state.clone()), operator(role))
                    .await
                    .unwrap_err()
                    .code(),
                "auth.forbidden"
            );
            assert_eq!(
                branding_favicon_delete(State(state.clone()), operator(role))
                    .await
                    .unwrap_err()
                    .code(),
                "auth.forbidden"
            );
            assert_eq!(
                branding_favicon_put(
                    State(state.clone()),
                    operator(role),
                    axum::http::HeaderMap::new(),
                    RawBody(axum::body::Bytes::new())
                )
                .await
                .unwrap_err()
                .code(),
                "auth.forbidden"
            );
        }
    }

    async fn assert_uploaded_icon(state: &Arc<AdminState>, scope: &str) -> Option<String> {
        use crate::auth::Role;
        use axum::body::to_bytes;
        let pixels = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            32,
            32,
            image::Rgba([64, 90, 220, 255]),
        ));
        let mut encoded = std::io::Cursor::new(Vec::new());
        pixels
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("image/png"),
        );
        let _ = branding_favicon_put(
            State(state.clone()),
            test_operator(scope, Role::Admin),
            headers,
            RawBody(encoded.into_inner().into()),
        )
        .await
        .unwrap();
        let version = branding_get(State(state.clone()))
            .await
            .unwrap()
            .0
            .favicon_version;
        assert!(version.is_some());
        let response = branding_favicon(State(state.clone())).await.unwrap();
        assert_eq!(
            response.headers()[axum::http::header::CONTENT_TYPE],
            "image/png"
        );
        assert_eq!(
            response.headers()[axum::http::header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        let bytes = to_bytes(response.into_body(), branding::MAX_FAVICON_BYTES)
            .await
            .unwrap();
        assert!(image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).is_ok());
        version
    }

    /// The branding row is one singleton; parallel database tests must not interleave their
    /// writes into it. Every test that touches it holds the shared advisory lock from
    /// `scratch::branding_lock` for its whole run.
    #[tokio::test]
    async fn database_branding_persists_rejects_other_roles_and_audits_every_write() {
        use crate::{auth::Role, scratch};
        let db = match scratch::pool().await {
            Ok(db) => db,
            Err(skip) => return skip.skip("branding persistence and authorization"),
        };
        let _guard = scratch::branding_lock(&db).await;
        let scope = scratch::scope("branding");
        let state = test_state(db.clone(), &scope);
        let operator = |role| test_operator(&scope, role);
        let before = BrandingSettings::from(&load(&state.db).await.unwrap());
        assert_forbidden(&state, &before, &scope).await;
        let mut custom = defaults();
        custom.product_name = "Example Mail".to_owned();
        custom.logo_text = "Example".to_owned();
        let _ = branding_put(
            State(state.clone()),
            operator(Role::Admin),
            Json(custom.clone()),
        )
        .await
        .unwrap();
        assert_eq!(
            branding_get(State(state.clone()))
                .await
                .unwrap()
                .0
                .product_name,
            custom.product_name
        );
        let version = assert_uploaded_icon(&state, &scope).await;
        let _ = branding_put(State(state.clone()), operator(Role::Admin), Json(custom))
            .await
            .unwrap();
        assert_eq!(
            branding_get(State(state.clone()))
                .await
                .unwrap()
                .0
                .favicon_version,
            version
        );
        let _ = branding_favicon_delete(State(state.clone()), operator(Role::Admin))
            .await
            .unwrap();
        assert!(
            branding_get(State(state.clone()))
                .await
                .unwrap()
                .0
                .favicon_version
                .is_none()
        );
        let _ = branding_reset(State(state.clone()), operator(Role::Admin))
            .await
            .unwrap();
        assert_eq!(
            BrandingSettings::from(&load(&state.db).await.unwrap()),
            defaults()
        );
        let actions: Vec<(String, String)> =
            sqlx::query_as("SELECT action,outcome FROM audit_log WHERE actor=$1 ORDER BY id")
                .bind(&scope)
                .fetch_all(&state.db)
                .await
                .unwrap();
        assert_eq!(
            actions
                .iter()
                .map(|(action, _)| action.as_str())
                .collect::<Vec<_>>(),
            [
                "branding.update",
                "branding.favicon.update",
                "branding.update",
                "branding.favicon.clear",
                "branding.reset"
            ]
        );
        assert!(actions.iter().all(|(_, outcome)| outcome == "ok"));
        let _ = branding_put(State(state.clone()), operator(Role::Admin), Json(before))
            .await
            .unwrap();
        sqlx::query("DELETE FROM audit_log WHERE actor=$1")
            .bind(&scope)
            .execute(&state.db)
            .await
            .unwrap();
    }

    fn test_user_state(db: sqlx::PgPool) -> Arc<UserState> {
        let upstream = crate::config::JmapSettings {
            base_url: "http://127.0.0.1:9".parse().unwrap(),
            connect_to: None,
        };
        let settings = crate::config::UserSettings {
            rules: crate::config::RulesSettings::default(),
            server: crate::config::SurfaceSettings {
                bind: "127.0.0.1:0".parse().unwrap(),
                public_origin: "https://example.org".parse().unwrap(),
                static_dir: None,
                trusted_proxies: vec![],
            },
            upstream: upstream.clone(),
            auth: None,
        };
        let jmap = crate::jmap::JmapTransport::for_test_http(&upstream).unwrap();
        Arc::new(UserState {
            settings,
            db,
            jmap,
            auth: None,
        })
    }

    /// The personal listener serves exactly the public reads the webmail shell needs, with the
    /// same document and icon the panel writes — and nothing that could change the brand.
    #[tokio::test]
    async fn personal_listener_serves_the_public_brand_without_permissions() {
        use crate::auth::Role;
        use crate::scratch;
        use axum::body::to_bytes;
        use tower::ServiceExt as _;

        let db = match scratch::pool().await {
            Ok(db) => db,
            Err(skip) => return skip.skip("personal listener public branding"),
        };
        let _guard = scratch::branding_lock(&db).await;
        let scope = scratch::scope("branding-user");
        let admin = test_state(db.clone(), &scope);
        let mut custom = defaults();
        custom.product_name = "Example Mail".to_owned();
        custom.logo_text = "Example".to_owned();
        let _ = branding_put(
            State(admin.clone()),
            test_operator(&scope, Role::Admin),
            Json(custom.clone()),
        )
        .await
        .unwrap();
        let version = assert_uploaded_icon(&admin, &scope).await;
        let user = test_user_state(db.clone());

        let request = |uri: &str| {
            axum::http::Request::builder()
                .uri(uri)
                .header("host", "example.org")
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let response = crate::app::user_router(user.clone())
            .oneshot(request("/api/v1/branding"))
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let document: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(document["product_name"], custom.product_name);
        assert_eq!(document["logo_text"], custom.logo_text);
        assert_eq!(document["favicon_version"], version.unwrap());
        assert_eq!(document["light"]["primary"], custom.light_primary);
        assert_eq!(document["dark"]["accent"], custom.dark_accent);

        let response = crate::app::user_router(user.clone())
            .oneshot(request("/api/v1/branding/favicon"))
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            response.headers()[axum::http::header::CONTENT_TYPE],
            "image/png"
        );
        let bytes = to_bytes(response.into_body(), branding::MAX_FAVICON_BYTES)
            .await
            .unwrap();
        assert!(image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).is_ok());

        // No write route exists on the personal listener, even for the most privileged role:
        // the path has only the public GET, so any mutation method is refused there. A real
        // browser mutation carries its origin; the origin boundary admits it and routing answers.
        let response = crate::app::user_router(user)
            .oneshot(
                axum::http::Request::builder()
                    .method("PUT")
                    .uri("/api/v1/branding")
                    .header("host", "example.org")
                    .header("origin", "https://example.org")
                    .body(axum::body::Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::METHOD_NOT_ALLOWED
        );

        let _ = branding_reset(State(admin), test_operator(&scope, Role::Admin))
            .await
            .unwrap();
    }
}
