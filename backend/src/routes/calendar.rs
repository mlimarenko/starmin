//! Calendar routes on the isolated user listener.

use crate::{
    app::UserState,
    audit,
    auth::user::User,
    calendar::{
        self, Calendar, CalendarEvent, CalendarImport, CalendarImportResult, CalendarWrite,
        CreatedResource, EventWindow, EventWrite, InvitationImport,
        invites::{self, RsvpWrite},
    },
    error::AppResult,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::json;
use std::sync::Arc;

#[utoipa::path(get, path="/api/v1/calendar/calendars", operation_id="listCalendars", tag="calendar",
    responses((status=200, body=Vec<Calendar>), (status=401), (status=403)))]
async fn list_calendars(user: User) -> AppResult<Json<Vec<Calendar>>> {
    Ok(Json(calendar::calendars(&user.jmap).await?))
}

#[utoipa::path(post, path="/api/v1/calendar/calendars", operation_id="createCalendar", tag="calendar",
    request_body=CalendarWrite, responses((status=201, body=CreatedResource), (status=400), (status=403)))]
async fn create_calendar(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<CalendarWrite>,
) -> AppResult<(StatusCode, Json<CreatedResource>)> {
    let result = audit::run(
        &state.db,
        &user,
        "calendar.create",
        "calendar",
        json!({}),
        calendar::create_calendar(&user.jmap, &input),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(result)))
}

#[utoipa::path(put, path="/api/v1/calendar/calendars/{id}", operation_id="updateCalendar", tag="calendar",
    params(("id"=String, Path)), request_body=CalendarWrite, responses((status=204), (status=400), (status=403), (status=404)))]
async fn update_calendar(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
    Json(input): Json<CalendarWrite>,
) -> AppResult<StatusCode> {
    audit::run(
        &state.db,
        &user,
        "calendar.update",
        &id,
        json!({}),
        calendar::update_calendar(&user.jmap, &id, &input),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path="/api/v1/calendar/calendars/{id}", operation_id="deleteCalendar", tag="calendar",
    params(("id"=String, Path)), responses((status=204), (status=403), (status=404), (status=409)))]
async fn delete_calendar(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    audit::run(
        &state.db,
        &user,
        "calendar.delete",
        &id,
        json!({}),
        calendar::delete_calendar(&user.jmap, &id),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path="/api/v1/calendar/events", operation_id="listCalendarEvents", tag="calendar",
    params(EventWindow), responses((status=200, body=Vec<CalendarEvent>), (status=400), (status=403), (status=404)))]
async fn list_events(
    user: User,
    Query(window): Query<EventWindow>,
) -> AppResult<Json<Vec<CalendarEvent>>> {
    Ok(Json(calendar::events(&user.jmap, &window).await?))
}

#[utoipa::path(post, path="/api/v1/calendar/events", operation_id="createCalendarEvent", tag="calendar",
    request_body=EventWrite, responses((status=201, body=CreatedResource), (status=400), (status=403), (status=409)))]
async fn create_event(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<EventWrite>,
) -> AppResult<(StatusCode, Json<CreatedResource>)> {
    let result = audit::run(
        &state.db,
        &user,
        "calendar.event.create",
        "event",
        json!({}),
        calendar::create_event(&user.jmap, &input),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(result)))
}

#[utoipa::path(get, path="/api/v1/calendar/events/{id}", operation_id="getCalendarEvent", tag="calendar",
    params(("id"=String, Path)), responses((status=200, body=CalendarEvent), (status=403), (status=404)))]
async fn get_event(user: User, Path(id): Path<String>) -> AppResult<Json<CalendarEvent>> {
    Ok(Json(calendar::get_event(&user.jmap, &id).await?))
}

#[utoipa::path(put, path="/api/v1/calendar/events/{id}", operation_id="updateCalendarEvent", tag="calendar",
    params(("id"=String, Path)), request_body=EventWrite, responses((status=204), (status=400), (status=403), (status=404), (status=409)))]
async fn update_event(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
    Json(input): Json<EventWrite>,
) -> AppResult<StatusCode> {
    audit::run(
        &state.db,
        &user,
        "calendar.event.update",
        &id,
        json!({}),
        calendar::update_event(&user.jmap, &id, &input),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path="/api/v1/calendar/events/{id}", operation_id="deleteCalendarEvent", tag="calendar",
    params(("id"=String, Path)), responses((status=204), (status=403), (status=404), (status=409)))]
async fn delete_event(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    audit::run(
        &state.db,
        &user,
        "calendar.event.delete",
        &id,
        json!({}),
        calendar::delete_event(&user.jmap, &id),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path="/api/v1/calendar/events/{id}/rsvp", operation_id="respondToCalendarEvent", tag="calendar",
    params(("id"=String, Path)), request_body=RsvpWrite, responses((status=204), (status=400), (status=403), (status=404), (status=409)))]
async fn rsvp(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
    Json(input): Json<RsvpWrite>,
) -> AppResult<StatusCode> {
    audit::run(
        &state.db,
        &user,
        "calendar.event.rsvp",
        &id,
        json!({}),
        invites::rsvp(&user.jmap, &id, &input),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path="/api/v1/calendar/events/{id}/export", operation_id="exportCalendarEvent", tag="calendar",
    params(("id"=String, Path)), responses((status=200, body=String, content_type="text/calendar"), (status=403), (status=404), (status=409)))]
async fn export_event(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let bytes = audit::run(
        &state.db,
        &user,
        "calendar.event.export",
        &id,
        json!({}),
        async { calendar::dav::export(&user.jmap, &id).await },
    )
    .await?;
    Ok(export_response(bytes))
}

/// One place sets the download headers, so the no-store cache policy is
/// unit-testable without a native round trip.
fn export_response(bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/calendar; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"event.ics\"",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        bytes,
    )
        .into_response()
}

#[utoipa::path(post, path="/api/v1/calendar/events/import", operation_id="importCalendarEvent", tag="calendar",
    request_body=CalendarImport, responses((status=200, body=CalendarImportResult), (status=400), (status=403), (status=404), (status=409)))]
async fn import_event(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<CalendarImport>,
) -> AppResult<Json<CalendarImportResult>> {
    let imported = audit::run(
        &state.db,
        &user,
        "calendar.event.import",
        &input.calendar_id,
        json!({}),
        async {
            calendar::import::import(
                &user.jmap,
                input.data.into_bytes(),
                &input.calendar_id,
                input.confirmed,
            )
            .await
        },
    )
    .await?;
    Ok(Json(imported))
}

#[utoipa::path(post, path="/api/v1/calendar/invitations/import", operation_id="importCalendarInvitation", tag="calendar",
    request_body=InvitationImport, responses((status=200, body=CalendarImportResult), (status=400), (status=403), (status=404), (status=409)))]
async fn import_invitation(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<InvitationImport>,
) -> AppResult<Json<CalendarImportResult>> {
    let imported = audit::run(
        &state.db,
        &user,
        "calendar.invitation.import",
        &input.message_id,
        json!({}),
        async {
            calendar::import::import_invitation(
                &user.jmap,
                &input.message_id,
                &input.blob_id,
                &input.calendar_id,
                input.confirmed,
            )
            .await
        },
    )
    .await?;
    Ok(Json(imported))
}

pub(crate) fn router() -> Router<Arc<UserState>> {
    Router::new()
        .route(
            "/calendar/calendars",
            get(list_calendars).post(create_calendar),
        )
        .route(
            "/calendar/calendars/{id}",
            axum::routing::put(update_calendar).delete(delete_calendar),
        )
        .route("/calendar/events", get(list_events).post(create_event))
        .route(
            "/calendar/events/import",
            post(import_event).layer(DefaultBodyLimit::max(calendar::MAX_IMPORT_REQUEST_BYTES)),
        )
        .route(
            "/calendar/invitations/import",
            post(import_invitation)
                .layer(DefaultBodyLimit::max(calendar::MAX_IMPORT_REQUEST_BYTES)),
        )
        .route(
            "/calendar/events/{id}",
            get(get_event).put(update_event).delete(delete_event),
        )
        .route("/calendar/events/{id}/rsvp", post(rsvp))
        .route("/calendar/events/{id}/export", get(export_event))
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(
        list_calendars,
        create_calendar,
        update_calendar,
        delete_calendar,
        list_events,
        create_event,
        get_event,
        update_event,
        delete_event,
        rsvp,
        export_event,
        import_event,
        import_invitation
    ),
    components(schemas(
        Calendar,
        calendar::CalendarRights,
        CalendarEvent,
        CalendarWrite,
        EventWrite,
        CreatedResource,
        calendar::Frequency,
        calendar::RecurrenceWrite,
        RsvpWrite,
        invites::ParticipationStatus,
        CalendarImport,
        InvitationImport,
        CalendarImportResult,
        calendar::ImportOutcome
    ))
)]
pub(crate) struct Api;
