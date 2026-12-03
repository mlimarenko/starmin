//! Contacts API for the mail-user surface: address books and `JSContact` cards.
//!
//! Every handler acts on the authenticated user's own native account only; the
//! request body never names an account, address book owner or principal. Card and
//! address-book ids are native JMAP ids passed to Stalwart, which re-checks the
//! caller's rights. Every mutation is audited without contents.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use serde::Deserialize;
use serde_json::json;
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::UserState;
use crate::audit;
use crate::auth::user::User;
use crate::contacts;
use crate::contacts::{
    AddressBookInput, AddressBookView, ContactDetail, ContactImportFailure, ContactImportResult,
    ContactInput, ContactPage, ContactSuggestion,
};
use crate::error::AppResult;

pub(crate) fn router() -> Router<Arc<UserState>> {
    Router::new()
        // Specific paths are declared before the id route for clarity; axum matches
        // static segments before parameters regardless.
        .route("/contacts", get(list).post(create))
        .route("/contacts/autocomplete", get(autocomplete))
        .route(
            "/contacts/import",
            post(import).layer(ContactImport::body_limit()),
        )
        .route("/contacts/{id}/export", get(export))
        .route(
            "/contacts/address-books",
            get(address_books).post(create_address_book),
        )
        .route(
            "/contacts/address-books/{id}",
            patch(update_address_book).delete(delete_address_book),
        )
        .route("/contacts/{id}", get(detail).patch(update).delete(remove))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        list,
        create,
        detail,
        update,
        remove,
        autocomplete,
        import,
        export,
        address_books,
        create_address_book,
        update_address_book,
        delete_address_book
    ),
    components(schemas(
        ContactPage,
        ContactDetail,
        ContactInput,
        ContactImportResult,
        ContactImportFailure,
        ContactSuggestion,
        AddressBookView,
        AddressBookInput,
        ContactImport,
    ))
)]
pub(crate) struct Api;

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct ContactListQuery {
    /// Match every case-insensitive query word across name, email, phone and organization.
    pub(crate) q: Option<String>,
    /// Restrict to one address book id.
    pub(crate) address_book: Option<String>,
    /// Nonnegative result position, at most 2147483647; defaults to zero.
    pub(crate) position: Option<i64>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct ContactSearchQuery {
    /// Search term for the type-ahead list.
    pub(crate) q: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ContactImport {
    /// The vCard file contents as text.
    pub(crate) content: String,
    pub(crate) address_book_id: String,
}

impl ContactImport {
    /// Room for a fully JSON-escaped import body, from the one decoded-byte
    /// constant and the address-book id bound owned by `contacts`.
    fn body_limit() -> DefaultBodyLimit {
        DefaultBodyLimit::max(contacts::MAX_IMPORT_REQUEST_BYTES)
    }
}

#[utoipa::path(
    get, operation_id = "contact_export", path = "/api/v1/contacts/{id}/export", tag = "contacts",
    params(("id" = String, Path, description = "Native contact id")),
    responses((status = 200, body = String, content_type = "text/vcard"), (status = 409, body = crate::error::ErrorBody))
)]
pub(crate) async fn export(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
) -> AppResult<Response> {
    // Native UID verification uploads a transient blob; audit it without contact contents.
    let bytes = audit::run(&state.db, &user, "contact.export", &id, json!({}), async {
        contacts::export(&user.jmap, &id).await
    })
    .await?;
    Ok(export_response(bytes))
}

/// One place sets the download headers, so the no-store cache policy is
/// unit-testable without a native round trip.
fn export_response(bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/vcard; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"contact.vcf\"",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        bytes,
    )
        .into_response()
}

#[utoipa::path(
    get,
    operation_id = "contact_list",
    path = "/api/v1/contacts",
    tag = "contacts",
    params(ContactListQuery),
    responses((status = 200, body = ContactPage), (status = 400, body = crate::error::ErrorBody))
)]
pub(crate) async fn list(
    user: User,
    Query(query): Query<ContactListQuery>,
) -> AppResult<Json<ContactPage>> {
    Ok(Json(
        contacts::list(
            &user.jmap,
            query.q.as_deref(),
            query.address_book.as_deref(),
            query.position.unwrap_or_default(),
        )
        .await?,
    ))
}

#[utoipa::path(
    get,
    operation_id = "contact_autocomplete",
    path = "/api/v1/contacts/autocomplete",
    tag = "contacts",
    params(ContactSearchQuery),
    responses((status = 200, body = [ContactSuggestion]))
)]
pub(crate) async fn autocomplete(
    user: User,
    Query(query): Query<ContactSearchQuery>,
) -> AppResult<Json<Vec<ContactSuggestion>>> {
    Ok(Json(
        contacts::autocomplete(&user.jmap, query.q.as_deref().unwrap_or_default()).await?,
    ))
}

#[utoipa::path(
    get,
    operation_id = "contact_get",
    path = "/api/v1/contacts/{id}",
    tag = "contacts",
    params(("id" = String, Path, description = "Native contact id")),
    responses((status = 200, body = ContactDetail), (status = 404, body = crate::error::ErrorBody))
)]
pub(crate) async fn detail(user: User, Path(id): Path<String>) -> AppResult<Json<ContactDetail>> {
    Ok(Json(contacts::get(&user.jmap, &id).await?))
}

#[utoipa::path(
    post,
    operation_id = "contact_create",
    path = "/api/v1/contacts",
    tag = "contacts",
    request_body = ContactInput,
    responses((status = 200, body = ContactDetail), (status = 400, body = crate::error::ErrorBody))
)]
pub(crate) async fn create(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<ContactInput>,
) -> AppResult<Json<ContactDetail>> {
    let created = audit::run(
        &state.db,
        &user,
        "contact.create",
        "contacts",
        json!({}),
        async { contacts::create(&user.jmap, &input).await },
    )
    .await?;
    Ok(Json(created))
}

#[utoipa::path(
    patch,
    operation_id = "contact_update",
    path = "/api/v1/contacts/{id}",
    tag = "contacts",
    params(("id" = String, Path, description = "Native contact id")),
    request_body = ContactInput,
    responses((status = 200, body = ContactDetail), (status = 404, body = crate::error::ErrorBody))
)]
pub(crate) async fn update(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
    Json(input): Json<ContactInput>,
) -> AppResult<Json<ContactDetail>> {
    let target = id.clone();
    let updated = audit::run(
        &state.db,
        &user,
        "contact.update",
        &target,
        json!({}),
        async { contacts::update(&user.jmap, &id, &input).await },
    )
    .await?;
    Ok(Json(updated))
}

#[utoipa::path(
    delete,
    operation_id = "contact_delete",
    path = "/api/v1/contacts/{id}",
    tag = "contacts",
    params(("id" = String, Path, description = "Native contact id")),
    responses((status = 204), (status = 404, body = crate::error::ErrorBody))
)]
pub(crate) async fn remove(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    let target = id.clone();
    audit::run(
        &state.db,
        &user,
        "contact.delete",
        &target,
        json!({}),
        async { contacts::delete(&user.jmap, &id).await },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    operation_id = "contact_import",
    path = "/api/v1/contacts/import",
    tag = "contacts",
    request_body = ContactImport,
    responses((status = 200, body = ContactImportResult), (status = 400, body = crate::error::ErrorBody))
)]
pub(crate) async fn import(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<ContactImport>,
) -> AppResult<Json<ContactImportResult>> {
    let imported = audit::run(
        &state.db,
        &user,
        "contact.import",
        "contacts",
        json!({}),
        async {
            contacts::import(
                &user.jmap,
                input.content.into_bytes(),
                &input.address_book_id,
            )
            .await
        },
    )
    .await?;
    Ok(Json(imported))
}

#[utoipa::path(
    get,
    operation_id = "address_book_list",
    path = "/api/v1/contacts/address-books",
    tag = "contacts",
    responses((status = 200, body = [AddressBookView]))
)]
pub(crate) async fn address_books(user: User) -> AppResult<Json<Vec<AddressBookView>>> {
    Ok(Json(contacts::address_books(&user.jmap).await?))
}

#[utoipa::path(
    post,
    operation_id = "address_book_create",
    path = "/api/v1/contacts/address-books",
    tag = "contacts",
    request_body = AddressBookInput,
    responses((status = 200, body = AddressBookView), (status = 400, body = crate::error::ErrorBody))
)]
pub(crate) async fn create_address_book(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<AddressBookInput>,
) -> AppResult<Json<AddressBookView>> {
    let created = audit::run(
        &state.db,
        &user,
        "address_book.create",
        "address_books",
        json!({}),
        async { contacts::create_address_book(&user.jmap, &input).await },
    )
    .await?;
    Ok(Json(created))
}

#[utoipa::path(
    patch,
    operation_id = "address_book_update",
    path = "/api/v1/contacts/address-books/{id}",
    tag = "contacts",
    params(("id" = String, Path, description = "Native address book id")),
    request_body = AddressBookInput,
    responses((status = 200, body = AddressBookView), (status = 404, body = crate::error::ErrorBody))
)]
pub(crate) async fn update_address_book(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
    Json(input): Json<AddressBookInput>,
) -> AppResult<Json<AddressBookView>> {
    let target = id.clone();
    let updated = audit::run(
        &state.db,
        &user,
        "address_book.update",
        &target,
        json!({}),
        async { contacts::update_address_book(&user.jmap, &id, &input).await },
    )
    .await?;
    Ok(Json(updated))
}

#[utoipa::path(
    delete,
    operation_id = "address_book_delete",
    path = "/api/v1/contacts/address-books/{id}",
    tag = "contacts",
    params(("id" = String, Path, description = "Native address book id")),
    responses((status = 204), (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody))
)]
pub(crate) async fn delete_address_book(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    let target = id.clone();
    // The UI confirms; the native default refuses a non-empty book, so the panel
    // asks Stalwart to remove its contents together with the book.
    audit::run(
        &state.db,
        &user,
        "address_book.delete",
        &target,
        json!({}),
        async { contacts::delete_address_book(&user.jmap, &id, true).await },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact body limit the `/contacts/import` route applies: the test
    /// drives bytes through `ContactImport::body_limit()`, not a duplicated cap.
    async fn import_status(body: Vec<u8>) -> StatusCode {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        let router = Router::new().route(
            "/contacts/import",
            post(|Json(_input): Json<ContactImport>| async { StatusCode::NO_CONTENT })
                .layer(ContactImport::body_limit()),
        );
        router
            .oneshot(
                Request::post("/contacts/import")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    fn escaped_boundary_body() -> Vec<u8> {
        let prefix = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:";
        let suffix = "\r\nEND:VCARD\r\n";
        let content = format!(
            "{prefix}{}{suffix}",
            "\"".repeat(contacts::MAX_IMPORT_BYTES - prefix.len() - suffix.len())
        );
        assert_eq!(content.len(), contacts::MAX_IMPORT_BYTES);
        let bytes =
            serde_json::to_vec(&json!({"content":content,"address_book_id":"book"})).unwrap();
        // The decoded file is bounded at 1 MiB, but its JSON form exceeds the
        // 2 MiB default, which is exactly the gap this route cap closes.
        assert!(bytes.len() > 2 * 1024 * 1024);
        bytes
    }

    #[tokio::test]
    async fn import_accepts_the_escaped_file_boundary_with_destination_metadata() {
        assert_eq!(
            import_status(escaped_boundary_body()).await,
            StatusCode::NO_CONTENT
        );
    }

    #[tokio::test]
    async fn import_rejects_a_body_above_the_shared_json_cap() {
        assert_eq!(
            import_status(vec![b'x'; contacts::MAX_IMPORT_REQUEST_BYTES + 1]).await,
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    #[tokio::test]
    async fn import_accepts_a_small_existing_request() {
        let body = serde_json::to_vec(&json!({
            "content":"BEGIN:VCARD\r\nVERSION:4.0\r\nFN:x\r\nEND:VCARD\r\n",
            "address_book_id":"book"
        }))
        .unwrap();
        assert_eq!(import_status(body).await, StatusCode::NO_CONTENT);
    }

    #[test]
    fn export_response_sets_no_store_cache_control_and_nosniff() {
        let response = export_response(b"BEGIN:VCARD\r\nEND:VCARD\r\n".to_vec());
        let headers = response.headers();
        assert_eq!(
            headers[header::CACHE_CONTROL].to_str().unwrap(),
            "private, no-store"
        );
        assert_eq!(
            headers[header::X_CONTENT_TYPE_OPTIONS].to_str().unwrap(),
            "nosniff"
        );
        assert_eq!(
            headers[header::CONTENT_TYPE].to_str().unwrap(),
            "text/vcard; charset=utf-8"
        );
        assert_eq!(
            headers[header::CONTENT_DISPOSITION].to_str().unwrap(),
            "attachment; filename=\"contact.vcf\""
        );
    }

    #[test]
    fn contact_transfer_contract_has_no_preview_or_account_selector() {
        let input: ContactImport =
            serde_json::from_value(json!({"content":"vcard","address_book_id":"book"})).unwrap();
        assert_eq!(input.address_book_id, "book");
        assert!(serde_json::from_value::<ContactImport>(json!({"content":"vcard"})).is_err());
        assert!(
            serde_json::from_value::<ContactImport>(
                json!({"content":"vcard","address_book_id":"book","accountId":"foreign"})
            )
            .is_err()
        );
        let document = serde_json::to_value(Api::openapi()).unwrap();
        let schema = &document["paths"]["/api/v1/contacts/import"]["post"]["responses"]["200"]["content"]
            ["application/json"]["schema"];
        assert_eq!(schema["$ref"], "#/components/schemas/ContactImportResult");
        assert!(document["paths"]["/api/v1/contacts/{id}/export"]["get"].is_object());
        assert!(
            document["components"]["schemas"]
                .get("ContactDraft")
                .is_none()
        );
    }

    #[test]
    fn contact_pagination_query_exposes_position_without_losing_filters() {
        let uri = "/api/v1/contacts?q=same&address_book=book&position=200"
            .parse()
            .unwrap();
        let Query(query) = Query::<ContactListQuery>::try_from_uri(&uri).unwrap();
        assert_eq!(query.position, Some(200));
        assert_eq!(query.q.as_deref(), Some("same"));
        assert_eq!(query.address_book.as_deref(), Some("book"));
        let uri = "/api/v1/contacts".parse().unwrap();
        let Query(query) = Query::<ContactListQuery>::try_from_uri(&uri).unwrap();
        assert_eq!(query.position.unwrap_or_default(), 0);
        let document = serde_json::to_value(Api::openapi()).unwrap();
        let parameters = document["paths"]["/api/v1/contacts"]["get"]["parameters"]
            .as_array()
            .unwrap();
        assert!(
            parameters
                .iter()
                .any(|parameter| parameter["name"] == "position")
        );
        let properties = &document["components"]["schemas"]["ContactPage"]["properties"];
        assert!(properties.get("position").is_some());
        assert!(properties.get("next_position").is_some());
    }
}
