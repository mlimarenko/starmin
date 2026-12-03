//! Native calendar import. Local iCalendar files and inbound scheduling
//! invitations are decoded by `CalendarEvent/parse` and written with
//! `CalendarEvent/set`; the panel never re-serializes the event and never sends
//! a scheduling message itself.
//!
//! Wire contract, verified against Stalwart v0.16.24: `CalendarEvent/parse`
//! (`crates/jmap/src/calendar_event/parse.rs`) returns one `JSCalendar` entry
//! per VEVENT; `CalendarEvent/set` keeps UID, timestamps and organizer native.
//! Scheduling outbound is native and is suppressed with `sendSchedulingMessages:
//! false`, so an import cannot mail attendees.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::{
    error::{AppError, AppResult},
    jmap::{CALENDARS, MAIL, UserJmap},
};

/// Decoded iCalendar file bound; one canonical source for the HTTP body cap too.
pub(crate) const MAX_IMPORT_BYTES: usize = 1024 * 1024;
/// Upper bound for the destination calendar id, validated before any native call.
pub(crate) const MAX_IMPORT_CALENDAR_ID_BYTES: usize = 1024;
/// A decoded byte may expand to six JSON bytes in the worst case (`\uXXXX`).
const JSON_ESCAPE_BYTES_PER_INPUT: usize = 6;
/// Fixed room for the JSON object braces, field names and `confirmed` metadata.
const IMPORT_REQUEST_ENVELOPE_BYTES: usize = 2048;
/// Worst-case JSON request body for a bounded import. Raises the route's body
/// limit for this endpoint only; the decoded 1 MiB limit is never changed.
pub(crate) const MAX_IMPORT_REQUEST_BYTES: usize = JSON_ESCAPE_BYTES_PER_INPUT
    * (MAX_IMPORT_BYTES + MAX_IMPORT_CALENDAR_ID_BYTES)
    + IMPORT_REQUEST_ENVELOPE_BYTES;

/// How an import resolved, stated explicitly instead of replaying a native write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ImportOutcome {
    /// A new native event was created in the destination calendar.
    Created,
    /// The UID already exists natively; nothing was written.
    AlreadyImported,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CalendarImportResult {
    pub(crate) id: String,
    pub(crate) uid: String,
    pub(crate) outcome: ImportOutcome,
}

fn import_invalid() -> AppError {
    AppError::invalid(
        "calendar.import_invalid",
        "The file does not contain exactly one valid iCalendar event",
    )
}

fn unsupported_method() -> AppError {
    AppError::invalid(
        "calendar.import_unsupported_method",
        "Import accepts an ordinary event, not an iTIP scheduling message",
    )
}

/// Decode one iCalendar blob on the server and return the parsed `JSCalendar`
/// entries. Native decoding is the sole authority; no local event parsing.
pub(crate) async fn parse_event(jmap: &UserJmap, content: Vec<u8>) -> AppResult<Vec<Value>> {
    let uploaded = jmap
        .upload(CALENDARS, content, "text/calendar")
        .await
        .map_err(|_| AppError::upstream("iCalendar upload failed"))?;
    let blob_id = uploaded["blobId"]
        .as_str()
        .ok_or_else(|| AppError::upstream("iCalendar upload acknowledgement is missing"))?;
    let result = jmap
        .call(
            CALENDARS,
            "CalendarEvent/parse",
            json!({"blobIds":[blob_id]}),
        )
        .await?;
    for field in ["notParsable", "notFound"] {
        if !result[field].is_null() && !result[field].is_array() {
            return Err(AppError::upstream(
                "iCalendar parse acknowledgement is malformed",
            ));
        }
        if result[field]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        {
            return Err(import_invalid());
        }
    }
    let parsed = result["parsed"]
        .as_object()
        .filter(|items| items.len() == 1)
        .ok_or_else(import_invalid)?;
    parsed
        .get(blob_id)
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(import_invalid)
}

/// Validate component nesting and the scheduling envelope without decoding properties.
/// File imports accept ordinary events; owned-mail imports require one REQUEST.
fn frame(content: &str, allowed_method: Option<&str>) -> AppResult<()> {
    let mut lines: Vec<String> = Vec::new();
    for line in content.lines() {
        if line.starts_with([' ', '\t']) {
            lines
                .last_mut()
                .ok_or_else(import_invalid)?
                .push_str(&line[1..]);
        } else {
            lines.push(line.to_owned());
        }
    }
    let mut stack: Vec<String> = Vec::new();
    let mut calendars = 0;
    let mut events = 0;
    let mut method_seen = false;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (name, value) = line.split_once(':').ok_or_else(import_invalid)?;
        let name = name.to_ascii_uppercase();
        match name.as_str() {
            "BEGIN" => {
                let component = value.to_ascii_uppercase();
                match (stack.last().map(String::as_str), component.as_str()) {
                    (None, "VCALENDAR") => calendars += 1,
                    (Some("VCALENDAR"), "VEVENT") => events += 1,
                    (Some("VCALENDAR"), "VTIMEZONE")
                    | (Some("VTIMEZONE"), "STANDARD" | "DAYLIGHT")
                    | (Some("VEVENT"), "VALARM") => {}
                    _ => return Err(import_invalid()),
                }
                stack.push(component);
            }
            "END" => {
                if stack.pop().as_deref() != Some(value.to_ascii_uppercase().as_str()) {
                    return Err(import_invalid());
                }
            }
            _ if name.split(';').next() == Some("METHOD") => {
                if stack.len() != 1
                    || stack[0] != "VCALENDAR"
                    || method_seen
                    || allowed_method != Some(value.trim().to_ascii_uppercase().as_str())
                {
                    return Err(unsupported_method());
                }
                method_seen = true;
            }
            _ if stack.is_empty() => return Err(import_invalid()),
            _ => {}
        }
    }
    if calendars != 1
        || events != 1
        || !stack.is_empty()
        || (allowed_method.is_some() && !method_seen)
    {
        return Err(import_invalid());
    }
    Ok(())
}

/// Preserve native event metadata; reject server/transport fields and patch
/// injection, and bind the event to the one destination calendar.
fn import_event(mut event: Value, calendar_id: &str) -> AppResult<Value> {
    let object = event.as_object_mut().ok_or_else(import_invalid)?;
    if object
        .keys()
        .any(|key| key.starts_with('#') || key.contains('/'))
        || object.get("@type").and_then(Value::as_str) != Some("Event")
        || object
            .get("uid")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        return Err(import_invalid());
    }
    // Native read/write metadata is never trusted from the parsed payload; the
    // destination calendar is the only membership written.
    for key in [
        "id",
        "accountId",
        "blobId",
        "href",
        "isOrigin",
        "calendarIds",
    ] {
        object.remove(key);
    }
    object.insert("calendarIds".into(), json!({calendar_id: true}));
    Ok(event)
}

async fn destination(jmap: &UserJmap, calendar_id: &str) -> AppResult<()> {
    if calendar_id.is_empty() || calendar_id.len() > MAX_IMPORT_CALENDAR_ID_BYTES {
        return Err(AppError::invalid(
            "calendar.invalid",
            "The destination calendar id is invalid",
        ));
    }
    let calendar = super::calendar(jmap, calendar_id).await?;
    if !(calendar.my_rights.may_write_all || calendar.my_rights.may_write_own) {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// Look up an existing native event by UID inside one calendar; the panel never
/// writes a second event for a UID it already holds.
async fn existing(jmap: &UserJmap, calendar_id: &str, uid: &str) -> AppResult<Option<String>> {
    let query = jmap
        .call(
            CALENDARS,
            "CalendarEvent/query",
            json!({"filter": {"inCalendar": calendar_id, "uid": uid}, "limit": 2}),
        )
        .await?;
    let ids = query["ids"]
        .as_array()
        .ok_or_else(|| AppError::upstream("Missing native event identifiers"))?;
    match ids.as_slice() {
        [] => Ok(None),
        [Value::String(id)] => Ok(Some(id.clone())),
        _ => Err(AppError::conflict(
            "calendar.import_ambiguous",
            "More than one native event already uses this UID",
        )),
    }
}

async fn create(
    jmap: &UserJmap,
    event: &Value,
    calendar_id: &str,
) -> AppResult<CalendarImportResult> {
    let fields = import_event(event.clone(), calendar_id)?;
    let uid = fields["uid"].as_str().unwrap_or_default().to_owned();
    if let Some(id) = existing(jmap, calendar_id, &uid).await? {
        return Ok(CalendarImportResult {
            id,
            uid,
            outcome: ImportOutcome::AlreadyImported,
        });
    }
    // `sendSchedulingMessages: false` is the single native switch that stops
    // outbound iTIP: no participant is ever mailed by an import.
    let response = jmap
        .call(
            CALENDARS,
            "CalendarEvent/set",
            json!({"create": {"resource": fields}, "sendSchedulingMessages": false}),
        )
        .await?;
    super::set_result(&response, "created", "resource")?;
    let id = response["created"]["resource"]["id"]
        .as_str()
        .ok_or_else(|| AppError::upstream("Missing created event identifier"))?
        .to_owned();
    Ok(CalendarImportResult {
        id,
        uid,
        outcome: ImportOutcome::Created,
    })
}

/// Import one iCalendar file into the caller's own calendar.
pub(crate) async fn import(
    jmap: &UserJmap,
    mut content: Vec<u8>,
    calendar_id: &str,
    confirmed: bool,
) -> AppResult<CalendarImportResult> {
    confirm(confirmed)?;
    if content.is_empty() {
        return Err(AppError::invalid(
            "calendar.import_empty",
            "The file is empty",
        ));
    }
    if content.len() > MAX_IMPORT_BYTES {
        return Err(AppError::invalid(
            "calendar.import_too_large",
            "The iCalendar file exceeds 1 MiB",
        ));
    }
    // A UTF-8 byte-order mark is encoding metadata, not a calendar property.
    if content.starts_with(&[0xef, 0xbb, 0xbf]) {
        content.drain(..3);
    }
    let text = std::str::from_utf8(&content).map_err(|_| import_invalid())?;
    frame(text, None)?;
    destination(jmap, calendar_id).await?;
    let mut events = parse_event(jmap, content).await?;
    if events.len() != 1 {
        return Err(AppError::invalid(
            "calendar.import_cardinality",
            "Import accepts exactly one event",
        ));
    }
    create(jmap, &events.remove(0), calendar_id).await
}

/// Import an inbound scheduling request carried as an attachment of the
/// caller's own mail. The part is resolved through the owned message, never a
/// submitted blob, href or foreign account.
pub(crate) async fn import_invitation(
    jmap: &UserJmap,
    message_id: &str,
    blob_id: &str,
    calendar_id: &str,
    confirmed: bool,
) -> AppResult<CalendarImportResult> {
    confirm(confirmed)?;
    destination(jmap, calendar_id).await?;
    let part = crate::mail::owned_part(jmap, message_id, blob_id).await?;
    if part.mime != "text/calendar" {
        return Err(AppError::invalid(
            "calendar.invitation_part",
            "The selected part is not an iCalendar attachment",
        ));
    }
    if part.size > MAX_IMPORT_BYTES as u64 {
        return Err(AppError::invalid(
            "calendar.import_too_large",
            "The iCalendar attachment exceeds 1 MiB",
        ));
    }
    let content = jmap
        .download(
            MAIL,
            &part.blob_id,
            &part.name.unwrap_or_default(),
            &part.mime,
            MAX_IMPORT_BYTES,
        )
        .await?;
    if content.len() > MAX_IMPORT_BYTES {
        return Err(AppError::invalid(
            "calendar.import_too_large",
            "The iCalendar attachment exceeds 1 MiB",
        ));
    }
    let text = std::str::from_utf8(&content).map_err(|_| import_invalid())?;
    // An invitation must be an iTIP REQUEST; REPLY and CANCEL are handled by the
    // native scheduling pipeline, not by creating a fresh event.
    frame(text, Some("REQUEST"))?;
    let mut events = parse_event(jmap, content).await?;
    if events.len() != 1 {
        return Err(AppError::invalid(
            "calendar.import_cardinality",
            "Import accepts exactly one event",
        ));
    }
    let event = events.remove(0);
    // The recipient must be a native participant of the parsed event and must
    // not be its organizer; otherwise this is not an inbound invitation.
    if !is_recipient(jmap, &event).await? {
        return Err(AppError::invalid(
            "calendar.invitation_not_recipient",
            "The authenticated user is not an invited attendee",
        ));
    }
    create(jmap, &event, calendar_id).await
}

fn confirm(confirmed: bool) -> AppResult<()> {
    if !confirmed {
        return Err(AppError::invalid(
            "calendar.import_unconfirmed",
            "Import requires explicit confirmation",
        ));
    }
    Ok(())
}

/// True when exactly one native identity of the caller appears as a
/// non-organizer participant of the parsed event.
async fn is_recipient(jmap: &UserJmap, event: &Value) -> AppResult<bool> {
    let identities = jmap
        .call(
            CALENDARS,
            "ParticipantIdentity/get",
            json!({"ids": null, "properties": ["id", "calendarAddress"]}),
        )
        .await?;
    let owned: Vec<&str> = identities["list"]
        .as_array()
        .ok_or_else(|| AppError::upstream("Missing native participant identities"))?
        .iter()
        .filter_map(|identity| identity["calendarAddress"].as_str())
        .collect();
    let participants = event["participants"].as_object();
    Ok(participants.is_some_and(|participants| {
        participants.values().any(|participant| {
            participant["roles"]["owner"] != true
                && participant["roles"]["chair"] != true
                && participant["calendarAddress"]
                    .as_str()
                    .is_some_and(|address| owned.iter().any(|o| o.eq_ignore_ascii_case(address)))
        }) && !participants.values().any(|participant| {
            participant["roles"]["owner"] == true
                && participant["calendarAddress"]
                    .as_str()
                    .is_some_and(|address| owned.iter().any(|o| o.eq_ignore_ascii_case(address)))
        })
    }))
}

/// Request body for a local-file import.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CalendarImport {
    pub(crate) calendar_id: String,
    /// The iCalendar file contents as text.
    pub(crate) data: String,
    /// Acknowledge that the file is imported into the named calendar.
    pub(crate) confirmed: bool,
}

/// Request body for an inbound invitation import.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct InvitationImport {
    pub(crate) message_id: String,
    /// Native blob id of the calendar attachment, from the owned message.
    pub(crate) blob_id: String,
    pub(crate) calendar_id: String,
    pub(crate) confirmed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_requires_one_calendar_and_one_event() {
        let one = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20260308T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        assert!(frame(one, None).is_ok());
        assert!(frame(&format!("{one}{one}"), None).is_err());
        assert!(
            frame(
                "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nUID:a\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
                None
            )
            .is_err()
        );
        assert!(frame("trailing", None).is_err());
        assert!(
            frame("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n", None)
                .is_ok()
        );
    }

    #[test]
    fn framing_rejects_itip_methods_case_insensitively() {
        for method in ["REQUEST", "REPLY", "CANCEL", "request"] {
            let content = format!(
                "BEGIN:VCALENDAR\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:a\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            );
            assert_eq!(
                frame(&content, None).unwrap_err().code(),
                "calendar.import_unsupported_method"
            );
        }
    }

    #[test]
    fn framing_preserves_timezone_components_and_rejects_malformed_nesting() {
        let file = "BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:America/New_York\r\nBEGIN:DAYLIGHT\r\nDTSTART:20260308T020000\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:u\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        assert!(frame(file, None).is_ok());
        assert!(frame(&file.replace("END:VEVENT", "END:VTIMEZONE"), None).is_err());
        assert!(frame(&format!("{file}UID:outside\r\n"), None).is_err());
    }

    #[test]
    fn only_the_owned_invitation_path_accepts_one_unfolded_request_method() {
        let request = "BEGIN:VCALENDAR\r\nMETHOD:RE\r\n QUEST\r\nBEGIN:VEVENT\r\nUID:u\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        assert!(frame(request, Some("REQUEST")).is_ok());
        assert!(frame(request, None).is_err());
        assert!(
            frame(
                &request.replace("BEGIN:VEVENT", "METHOD:CANCEL\r\nBEGIN:VEVENT"),
                Some("REQUEST")
            )
            .is_err()
        );
        assert!(frame(&request.replace("RE\r\n QUEST", "REPLY"), Some("REQUEST")).is_err());
    }

    #[test]
    fn import_event_strips_transport_fields_and_binds_one_calendar() {
        let parsed = json!({"@type":"Event","uid":"u","title":"t",
            "calendarIds":{"foreign":true},"id":"x","blobId":"b","isOrigin":true});
        let event = import_event(parsed, "own").unwrap();
        assert_eq!(event["calendarIds"], json!({"own":true}));
        assert!(event.get("id").is_none());
        assert!(event.get("blobId").is_none());
        assert!(event.get("isOrigin").is_none());
        assert_eq!(event["uid"], "u");
        for bad in [
            json!({"@type":"Todo","uid":"u"}),
            json!({"@type":"Event"}),
            json!({"@type":"Event","uid":""}),
        ] {
            assert!(import_event(bad, "own").is_err());
        }
    }

    #[test]
    fn confirmation_and_bounds_are_enforced_before_native_calls() {
        assert_eq!(
            confirm(false).unwrap_err().code(),
            "calendar.import_unconfirmed"
        );
        assert!(confirm(true).is_ok());
        assert_eq!(
            MAX_IMPORT_REQUEST_BYTES,
            6 * (MAX_IMPORT_BYTES + 1024) + 2048
        );
    }
}
