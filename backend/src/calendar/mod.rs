//! Personal Calendar/CalendarEvent boundary for Stalwart v0.16.24.
//! Native recurrence expansion and scheduling remain on the server.

pub(crate) mod invites;

pub(crate) mod dav;
pub(crate) mod import;
#[cfg(test)]
mod transfer_tests;
pub(crate) use import::{
    CalendarImport, CalendarImportResult, ImportOutcome, InvitationImport, MAX_IMPORT_REQUEST_BYTES,
};

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::{
    error::{AppError, AppResult},
    jmap::{CALENDARS, UserJmap},
};

#[derive(Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "These independent permission flags preserve the native Calendar myRights wire schema"
)]
pub(crate) struct CalendarRights {
    pub(crate) may_read_items: bool,
    pub(crate) may_write_all: bool,
    pub(crate) may_write_own: bool,
    #[serde(rename = "mayRSVP")]
    pub(crate) may_rsvp: bool,
    pub(crate) may_delete: bool,
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Calendar {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) color: Option<String>,
    pub(crate) time_zone: Option<String>,
    pub(crate) is_default: bool,
    pub(crate) my_rights: CalendarRights,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CalendarWrite {
    pub(crate) name: String,
    pub(crate) color: String,
    pub(crate) time_zone: String,
}

impl CalendarWrite {
    fn native(&self) -> AppResult<Value> {
        text(&self.name, 200, false)?;
        zone(&self.time_zone)?;
        if self.color.len() != 7
            || !self.color.starts_with('#')
            || !self.color[1..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid(
                "Calendar color must be a six-digit hexadecimal color",
            ));
        }
        Ok(json!({"name": self.name, "color": self.color, "timeZone": self.time_zone}))
    }
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CalendarEvent {
    pub(crate) id: String,
    pub(crate) base_event_id: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) start: String,
    pub(crate) duration: String,
    pub(crate) time_zone: Option<String>,
    #[serde(default)]
    pub(crate) show_without_time: bool,
    pub(crate) is_origin: bool,
    pub(crate) utc_start: String,
    pub(crate) utc_end: String,
    pub(crate) calendar_ids: std::collections::BTreeMap<String, bool>,
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecurrenceWrite {
    pub(crate) frequency: Frequency,
    pub(crate) interval: u32,
    pub(crate) count: u32,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EventWrite {
    pub(crate) calendar_id: String,
    pub(crate) title: String,
    pub(crate) description: String,
    /// `JSCalendar` `LocalDateTime`, without a UTC suffix or offset.
    pub(crate) start: String,
    /// IANA timezone, interpreted by Stalwart, not by the browser's timezone.
    pub(crate) time_zone: String,
    pub(crate) all_day: bool,
    /// Timed events use minutes; all-day events use whole multiples of 1440.
    pub(crate) duration_minutes: u32,
    /// Omission preserves recurrence on edit. `clear_recurrence` removes it explicitly.
    pub(crate) recurrence: Option<RecurrenceWrite>,
    #[serde(default)]
    pub(crate) clear_recurrence: bool,
    /// Omission preserves alerts on edit; zero explicitly removes alerts.
    pub(crate) alert_minutes: Option<u32>,
    /// Set on creation only. Editing participants uses native scheduling, not SMTP.
    pub(crate) attendees: Option<Vec<String>>,
}

impl EventWrite {
    fn native(&self, create: bool) -> AppResult<Value> {
        object_id(&self.calendar_id)?;
        text(&self.title, 500, false)?;
        text(&self.description, 20_000, true)?;
        zone(&self.time_zone)?;
        let start = local_time(&self.start)?;
        if self.duration_minutes == 0 || self.duration_minutes > 525_600 {
            return Err(invalid(
                "Event duration must be between one minute and one year",
            ));
        }
        if self.all_day
            && (start.time() != chrono::NaiveTime::MIN
                || !self.duration_minutes.is_multiple_of(1440))
        {
            return Err(invalid(
                "All-day events require midnight and a whole-day duration",
            ));
        }
        let duration = if self.all_day {
            format!("P{}D", self.duration_minutes / 1440)
        } else {
            format!("PT{}M", self.duration_minutes)
        };
        let mut value = json!({"title": self.title, "description": self.description,
            "start": self.start, "timeZone": self.time_zone, "showWithoutTime": self.all_day,
            "duration": duration, "calendarIds": {&self.calendar_id: true}});
        if create {
            value["@type"] = json!("Event");
        }
        if let Some(recurrence) = &self.recurrence {
            if self.clear_recurrence
                || recurrence.interval == 0
                || recurrence.interval > 366
                || recurrence.count == 0
                || recurrence.count > 1000
            {
                return Err(invalid(
                    "Recurrence requires bounded positive interval and count",
                ));
            }
            // Stalwart's pinned native schema uses singular recurrenceRule.
            value["recurrenceRule"] = json!({"@type": "RecurrenceRule",
                "frequency": recurrence.frequency, "interval": recurrence.interval,
                "count": recurrence.count});
        } else if self.clear_recurrence {
            value["recurrenceRule"] = Value::Null;
            value["recurrenceOverrides"] = Value::Null;
        }
        if let Some(minutes) = self.alert_minutes {
            if minutes > 40_320 {
                return Err(invalid("Alert must be within four weeks"));
            }
            value["useDefaultAlerts"] = json!(false);
            value["alerts"] = if minutes == 0 {
                Value::Null
            } else {
                json!({"reminder": {"@type": "Alert", "action": "display",
                    "trigger": {"@type": "OffsetTrigger", "offset": format!("-PT{minutes}M"),
                        "relativeTo": "start"}}})
            };
        }
        if let Some(attendees) = &self.attendees {
            if !create {
                return Err(invalid(
                    "Participants cannot be replaced through event editing",
                ));
            }
            if attendees.len() > 100 {
                return Err(invalid("At most 100 attendees are allowed"));
            }
            let mut participants = serde_json::Map::new();
            let mut seen = std::collections::BTreeSet::new();
            for (index, email) in attendees.iter().enumerate() {
                if email.len() > 254
                    || email.matches('@').count() != 1
                    || email.starts_with('@')
                    || email.ends_with('@')
                    || email
                        .chars()
                        .any(|c| c.is_whitespace() || c.is_control() || ":/\\<>".contains(c))
                    || !seen.insert(email.to_ascii_lowercase())
                {
                    return Err(invalid("Attendees must be distinct email addresses"));
                }
                participants.insert(
                    format!("attendee{index}"),
                    json!({"@type": "Participant",
                    "calendarAddress": format!("mailto:{email}"), "kind": "individual",
                    "participationStatus": "needs-action"}),
                );
            }
            value["participants"] = Value::Object(participants);
            // Native set assigns the authenticated account's organizer address.
        }
        Ok(value)
    }
}

#[derive(Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
pub(crate) struct EventWindow {
    pub(crate) calendar_id: String,
    pub(crate) after: String,
    pub(crate) before: String,
    pub(crate) time_zone: String,
}

impl EventWindow {
    fn native(&self) -> AppResult<Value> {
        object_id(&self.calendar_id)?;
        zone(&self.time_zone)?;
        let after = local_time(&self.after)?;
        let before = local_time(&self.before)?;
        let range = before - after;
        if range <= chrono::Duration::zero() || range > chrono::Duration::days(93) {
            return Err(invalid("Event window must be positive and at most 93 days"));
        }
        Ok(
            json!({"filter": {"inCalendar": self.calendar_id, "after": self.after, "before": self.before},
            "sort": [{"property": "start", "isAscending": true}], "timeZone": self.time_zone,
            "expandRecurrences": true, "limit": 501}),
        )
    }
}

pub(crate) fn invalid(message: &str) -> AppError {
    AppError::invalid("calendar.invalid", message)
}

pub(crate) fn object_id(value: &str) -> AppResult<()> {
    if value.is_empty()
        || value.len() > 256
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(invalid("Invalid calendar object identifier"));
    }
    Ok(())
}

fn text(value: &str, max: usize, allow_empty: bool) -> AppResult<()> {
    if (!allow_empty && value.trim().is_empty()) || value.len() > max || value.contains('\0') {
        return Err(invalid("Invalid calendar text length"));
    }
    Ok(())
}

fn zone(value: &str) -> AppResult<()> {
    // Match the IANA database used by calcard in the pinned native version.
    if value.is_empty() || value.len() > 100 || value.parse::<chrono_tz::Tz>().is_err() {
        return Err(invalid("Invalid timezone identifier"));
    }
    Ok(())
}

fn local_time(value: &str) -> AppResult<NaiveDateTime> {
    if value.len() != 19 {
        return Err(invalid("Expected local date-time YYYY-MM-DDTHH:MM:SS"));
    }
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
        .map_err(|_| invalid("Invalid local date-time"))
}

fn list<T: serde::de::DeserializeOwned>(response: &Value) -> AppResult<Vec<T>> {
    serde_json::from_value(response["list"].clone())
        .map_err(|_| AppError::upstream("Invalid native calendar response"))
}

pub(crate) async fn calendars(jmap: &UserJmap) -> AppResult<Vec<Calendar>> {
    list(
        &jmap
            .call(
                CALENDARS,
                "Calendar/get",
                json!({"ids": null,
        "properties": ["id", "name", "color", "timeZone", "isDefault", "myRights"]}),
            )
            .await?,
    )
}

async fn calendar(jmap: &UserJmap, id: &str) -> AppResult<Calendar> {
    object_id(id)?;
    let response = jmap
        .call(
            CALENDARS,
            "Calendar/get",
            json!({"ids": [id],
        "properties": ["id", "name", "color", "timeZone", "isDefault", "myRights"]}),
        )
        .await?;
    list::<Calendar>(&response)?
        .into_iter()
        .find(|item| item.id == id)
        .ok_or(AppError::NotFound("calendar"))
}

pub(crate) async fn events(jmap: &UserJmap, window: &EventWindow) -> AppResult<Vec<CalendarEvent>> {
    let args = window.native()?;
    if !calendar(jmap, &window.calendar_id)
        .await?
        .my_rights
        .may_read_items
    {
        return Err(AppError::Forbidden);
    }
    let query = jmap.call(CALENDARS, "CalendarEvent/query", args).await?;
    let ids = query["ids"]
        .as_array()
        .ok_or_else(|| AppError::upstream("Missing native event identifiers"))?;
    if ids.len() > 500 {
        return Err(invalid("Too many events; choose a smaller window"));
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    list(
        &jmap
            .call(
                CALENDARS,
                "CalendarEvent/get",
                json!({"ids": ids, "timeZone": window.time_zone,
        "properties": ["id", "baseEventId", "title", "description", "start", "duration", "timeZone",
            "showWithoutTime", "isOrigin", "utcStart", "utcEnd", "calendarIds"]}),
            )
            .await?,
    )
}

pub(crate) async fn get_event(jmap: &UserJmap, id: &str) -> AppResult<CalendarEvent> {
    object_id(id)?;
    let response = jmap
        .call(
            CALENDARS,
            "CalendarEvent/get",
            json!({"ids": [id],
        "properties": ["id", "baseEventId", "title", "description", "start", "duration", "timeZone",
            "showWithoutTime", "isOrigin", "utcStart", "utcEnd", "calendarIds"]}),
        )
        .await?;
    list::<CalendarEvent>(&response)?
        .into_iter()
        .find(|event| event.id == id)
        .ok_or(AppError::NotFound("event"))
}

/// Exact own-account resource and state for guarded mutations; no browser patch is accepted.
pub(crate) async fn native_event(jmap: &UserJmap, id: &str) -> AppResult<(Value, String)> {
    object_id(id)?;
    let response = jmap
        .call(CALENDARS, "CalendarEvent/get", json!({"ids": [id]}))
        .await?;
    let event = response["list"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == id))
        .ok_or(AppError::NotFound("event"))?
        .clone();
    let state = response["state"]
        .as_str()
        .ok_or_else(|| AppError::upstream("Missing native event state"))?
        .to_owned();
    Ok((event, state))
}

pub(crate) async fn require_right(jmap: &UserJmap, event: &Value, rsvp: bool) -> AppResult<()> {
    let ids = event["calendarIds"]
        .as_object()
        .filter(|ids| !ids.is_empty())
        .ok_or_else(|| AppError::upstream("Missing native event calendars"))?;
    for (id, member) in ids {
        if member != true {
            return Err(AppError::upstream("Invalid native calendar membership"));
        }
        let rights = calendar(jmap, id).await?.my_rights;
        if if rsvp {
            !rights.may_rsvp
        } else {
            !(rights.may_write_all || rights.may_write_own)
        } {
            return Err(AppError::Forbidden);
        }
    }
    Ok(())
}

pub(crate) fn require_origin(event: &Value) -> AppResult<()> {
    if event["isOrigin"] != true {
        return Err(AppError::Forbidden);
    }
    if !event["baseEventId"].is_null() {
        return Err(invalid(
            "Edit the recurring series, not an expanded occurrence",
        ));
    }
    Ok(())
}

pub(crate) fn set_result(response: &Value, kind: &str, id: &str) -> AppResult<()> {
    let error_key = match kind {
        "created" => "notCreated",
        "updated" => "notUpdated",
        _ => "notDestroyed",
    };
    if let Some(error) = response[error_key].get(id) {
        return Err(match error["type"].as_str() {
            Some("forbidden") => AppError::Forbidden,
            Some("notFound") => AppError::NotFound("calendar resource"),
            Some("invalidProperties") => invalid("Calendar change was rejected"),
            Some("calendarHasEvent") => AppError::conflict(
                "calendar.not_empty",
                "Delete events individually before deleting the calendar",
            ),
            _ => AppError::conflict(
                "calendar.conflict",
                "Calendar changed or scheduling was rejected; reload before retrying",
            ),
        });
    }
    let success = if kind == "destroyed" {
        response[kind]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|value| value == id))
    } else {
        response[kind].get(id).is_some()
    };
    if !success {
        return Err(AppError::upstream(
            "Missing native calendar mutation outcome",
        ));
    }
    Ok(())
}

#[derive(Serialize, ToSchema)]
pub(crate) struct CreatedResource {
    pub(crate) id: String,
}

pub(crate) async fn create_calendar(
    jmap: &UserJmap,
    input: &CalendarWrite,
) -> AppResult<CreatedResource> {
    let response = jmap
        .call(
            CALENDARS,
            "Calendar/set",
            json!({"create": {"resource": input.native()?}}),
        )
        .await?;
    created(&response)
}

fn created(response: &Value) -> AppResult<CreatedResource> {
    set_result(response, "created", "resource")?;
    Ok(CreatedResource {
        id: response["created"]["resource"]["id"]
            .as_str()
            .ok_or_else(|| AppError::upstream("Missing created calendar identifier"))?
            .to_owned(),
    })
}

pub(crate) async fn update_calendar(
    jmap: &UserJmap,
    id: &str,
    input: &CalendarWrite,
) -> AppResult<()> {
    let fields = input.native()?;
    if !calendar(jmap, id).await?.my_rights.may_write_all {
        return Err(AppError::Forbidden);
    }
    let response = jmap
        .call(CALENDARS, "Calendar/set", json!({"update": {id: fields}}))
        .await?;
    set_result(&response, "updated", id)
}

pub(crate) async fn delete_calendar(jmap: &UserJmap, id: &str) -> AppResult<()> {
    if !calendar(jmap, id).await?.my_rights.may_delete {
        return Err(AppError::Forbidden);
    }
    // Native guard refuses nonempty containers instead of silently deleting scheduled events.
    let response = jmap
        .call(
            CALENDARS,
            "Calendar/set",
            json!({"destroy": [id], "onDestroyRemoveEvents": false}),
        )
        .await?;
    set_result(&response, "destroyed", id)
}

pub(crate) async fn create_event(
    jmap: &UserJmap,
    input: &EventWrite,
) -> AppResult<CreatedResource> {
    let fields = input.native(true)?;
    let rights = calendar(jmap, &input.calendar_id).await?.my_rights;
    if !(rights.may_write_all || rights.may_write_own) {
        return Err(AppError::Forbidden);
    }
    let response = jmap
        .call(
            CALENDARS,
            "CalendarEvent/set",
            json!({"create": {"resource": fields},
        "sendSchedulingMessages": true}),
        )
        .await?;
    created(&response)
}

pub(crate) async fn update_event(jmap: &UserJmap, id: &str, input: &EventWrite) -> AppResult<()> {
    let mut fields = input.native(false)?;
    let (event, state) = native_event(jmap, id).await?;
    require_origin(&event)?;
    require_right(jmap, &event, false).await?;
    if event["calendarIds"][&input.calendar_id] != true {
        return Err(AppError::Forbidden);
    }
    // Editing content must not collapse native membership in multiple calendars.
    fields
        .as_object_mut()
        .ok_or_else(|| invalid("Invalid event fields"))?
        .remove("calendarIds");
    let response = jmap
        .call(
            CALENDARS,
            "CalendarEvent/set",
            json!({"update": {id: fields},
        "ifInState": state, "sendSchedulingMessages": true}),
        )
        .await?;
    set_result(&response, "updated", id)
}

pub(crate) async fn delete_event(jmap: &UserJmap, id: &str) -> AppResult<()> {
    let (event, state) = native_event(jmap, id).await?;
    require_origin(&event)?;
    require_right(jmap, &event, false).await?;
    let response = jmap
        .call(
            CALENDARS,
            "CalendarEvent/set",
            json!({"destroy": [id],
        "ifInState": state, "sendSchedulingMessages": true}),
        )
        .await?;
    set_result(&response, "destroyed", id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> EventWrite {
        serde_json::from_value(
            json!({"calendar_id":"a", "title":"Meeting", "description":"",
            "start":"2026-03-08T09:00:00", "time_zone":"America/New_York", "all_day":false,
            "duration_minutes":60}),
        )
        .unwrap()
    }

    #[test]
    fn unknown_timezone_is_rejected_for_create_and_update() {
        let mut event = input();
        event.time_zone = "Not/AZone".into();
        for create in [true, false] {
            assert_eq!(event.native(create).unwrap_err().code(), "calendar.invalid");
        }
    }

    #[test]
    fn timezone_database_membership_is_shared_by_events_calendars_and_windows() {
        for supported in [
            "UTC",
            "Etc/UTC",
            "Europe/Moscow",
            "America/New_York",
            "US/Eastern",
            "Asia/Kathmandu",
        ] {
            let mut event = input();
            event.time_zone = supported.into();
            for create in [true, false] {
                assert_eq!(event.native(create).unwrap()["timeZone"], supported);
            }
            assert!(
                CalendarWrite {
                    name: "Example".into(),
                    color: "#123456".into(),
                    time_zone: supported.into()
                }
                .native()
                .is_ok()
            );
            assert!(
                EventWindow {
                    calendar_id: "a".into(),
                    after: "2026-03-01T00:00:00".into(),
                    before: "2026-03-31T00:00:00".into(),
                    time_zone: supported.into()
                }
                .native()
                .is_ok()
            );
        }
        for unsupported in [
            "",
            " ",
            "Not/AZone",
            "america/new_york",
            "Europe/Moscow ",
            &"a".repeat(101),
        ] {
            assert_eq!(zone(unsupported).unwrap_err().code(), "calendar.invalid");
        }
        let mut value = json!({"calendar_id":"a", "title":"Example", "description":"", "start":"2026-03-08T00:00:00", "all_day":true, "duration_minutes":1440});
        assert!(serde_json::from_value::<EventWrite>(value.clone()).is_err());
        value["time_zone"] = Value::Null;
        assert!(serde_json::from_value::<EventWrite>(value).is_err());
    }

    #[test]
    fn accepted_iana_zone_keeps_dst_wall_time_and_calendar_day_arithmetic() {
        use chrono::TimeZone;
        let selected: chrono_tz::Tz = "America/New_York".parse().unwrap();
        let before = selected
            .from_local_datetime(&local_time("2026-03-01T09:00:00").unwrap())
            .single()
            .unwrap();
        let after = selected
            .from_local_datetime(&local_time("2026-03-08T09:00:00").unwrap())
            .single()
            .unwrap();
        assert_eq!(
            before.with_timezone(&chrono::Utc).to_rfc3339(),
            "2026-03-01T14:00:00+00:00"
        );
        assert_eq!(
            after.with_timezone(&chrono::Utc).to_rfc3339(),
            "2026-03-08T13:00:00+00:00"
        );
        let start = selected
            .from_local_datetime(&local_time("2026-03-08T00:00:00").unwrap())
            .single()
            .unwrap();
        let end = selected
            .from_local_datetime(&local_time("2026-03-09T00:00:00").unwrap())
            .single()
            .unwrap();
        assert_eq!((end - start).num_hours(), 23);
        let mut event = input();
        event.start = "2026-03-08T00:00:00".into();
        event.all_day = true;
        event.duration_minutes = 1440;
        let fields = event.native(true).unwrap();
        assert_eq!(fields["start"], "2026-03-08T00:00:00");
        assert_eq!(fields["duration"], "P1D");
        assert_eq!(fields["timeZone"], "America/New_York");
    }

    #[test]
    fn native_shape_keeps_dst_wall_time_and_singular_recurrence() {
        let mut event = input();
        event.recurrence = Some(RecurrenceWrite {
            frequency: Frequency::Weekly,
            interval: 1,
            count: 5,
        });
        event.alert_minutes = Some(15);
        let native = event.native(true).unwrap();
        assert_eq!(native["start"], "2026-03-08T09:00:00");
        assert_eq!(native["timeZone"], "America/New_York");
        assert_eq!(native["recurrenceRule"]["frequency"], "weekly");
        assert!(native.get("recurrenceRules").is_none());
        assert_eq!(native["alerts"]["reminder"]["trigger"]["offset"], "-PT15M");
        assert!(native.get("organizerCalendarAddress").is_none());
    }

    #[test]
    fn all_day_is_a_calendar_day_not_twenty_four_utc_hours() {
        let mut event = input();
        event.all_day = true;
        event.start = "2026-03-08T00:00:00".into();
        event.duration_minutes = 1440;
        let native = event.native(true).unwrap();
        assert_eq!(native["duration"], "P1D");
        assert_eq!(native["showWithoutTime"], true);
        event.duration_minutes = 60;
        assert!(event.native(true).is_err());
    }

    #[test]
    fn refuses_account_patch_and_organizer_inputs() {
        for property in [
            "accountId",
            "organizerCalendarAddress",
            "participants/a/roles",
            "replyTo",
        ] {
            let mut value = json!({"calendar_id":"a", "title":"Meeting", "description":"",
                "start":"2026-03-08T09:00:00", "time_zone":"America/New_York", "all_day":false,
                "duration_minutes":60});
            assert!(serde_json::from_value::<EventWrite>(value.clone()).is_ok());
            value[property] = json!("foreign");
            assert!(serde_json::from_value::<EventWrite>(value).is_err());
        }
        for id in ["#foreign", "a/b", "a~b", "", "../a"] {
            assert!(object_id(id).is_err());
        }
        assert!(require_origin(&json!({"isOrigin": false})).is_err());
        assert!(require_origin(&json!({"isOrigin": true, "baseEventId": "a"})).is_err());
    }

    #[test]
    fn edit_preserves_omitted_recurrence_alerts_and_participants() {
        let native = input().native(false).unwrap();
        for property in [
            "recurrenceRule",
            "recurrenceOverrides",
            "alerts",
            "participants",
            "@type",
        ] {
            assert!(native.get(property).is_none());
        }
        let mut event = input();
        event.attendees = Some(vec!["attendee@example.com".into()]);
        assert!(event.native(false).is_err());
    }

    #[test]
    fn native_set_failure_is_not_success() {
        assert!(
            set_result(
                &json!({"notUpdated":{"a":{"type":"forbidden"}}}),
                "updated",
                "a"
            )
            .is_err()
        );
        assert!(set_result(&json!({}), "updated", "a").is_err());
        assert!(set_result(&json!({"updated":{"a":null}}), "updated", "a").is_ok());
    }
}
