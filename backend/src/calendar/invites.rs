//! RSVP is a native, guarded CalendarEvent/set, never a second mail submission.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use super::{invalid, native_event, require_right, set_result};
use crate::{
    error::{AppError, AppResult},
    jmap::{CALENDARS, UserJmap},
};

#[derive(Clone, Copy, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ParticipationStatus {
    Accepted,
    Declined,
    Tentative,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RsvpWrite {
    pub(crate) status: ParticipationStatus,
}

/// Select from native authenticated identities, never from a browser email or organizer.
fn participant(event: &Value, identities: &Value) -> AppResult<String> {
    if event["isOrigin"] != false {
        return Err(AppError::Forbidden);
    }
    let identities = identities["list"]
        .as_array()
        .ok_or_else(|| AppError::upstream("Missing native participant identities"))?;
    let participants = event["participants"]
        .as_object()
        .ok_or(AppError::Forbidden)?;
    let matching = participants
        .iter()
        .filter(|(_, value)| {
            value["roles"]["owner"] != true
                && value["roles"]["chair"] != true
                && value["calendarAddress"].as_str().is_some_and(|address| {
                    identities.iter().any(|identity| {
                        identity["calendarAddress"]
                            .as_str()
                            .is_some_and(|owned| owned.eq_ignore_ascii_case(address))
                    })
                })
        })
        .collect::<Vec<_>>();
    if matching.len() != 1 {
        return Err(AppError::Forbidden);
    }
    let key = matching[0].0;
    // Escape a native JSON pointer segment; callers cannot supply the segment.
    Ok(key.replace('~', "~0").replace('/', "~1"))
}

pub(crate) async fn rsvp(jmap: &UserJmap, id: &str, input: &RsvpWrite) -> AppResult<()> {
    let (event, state) = native_event(jmap, id).await?;
    if !event["baseEventId"].is_null() {
        return Err(invalid("Respond to the series, not an expanded occurrence"));
    }
    require_right(jmap, &event, true).await?;
    let identities = jmap
        .call(
            CALENDARS,
            "ParticipantIdentity/get",
            json!({"ids": null, "properties": ["id", "calendarAddress"]}),
        )
        .await?;
    let key = participant(&event, &identities)?;
    let patch = format!("participants/{key}/participationStatus");
    let response = jmap
        .call(
            CALENDARS,
            "CalendarEvent/set",
            json!({"update": {id: {patch: input.status}},
        "ifInState": state, "sendSchedulingMessages": true}),
        )
        .await?;
    set_result(&response, "updated", id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_native_owned_non_organizer_can_reply() {
        let mut event = json!({"isOrigin": false, "participants": {
            "organizer": {"calendarAddress":"mailto:organizer@example.com", "roles":{"owner":true}},
            "attendee/key": {"calendarAddress":"mailto:attendee@example.com"}}});
        let identities = json!({"list":[{"calendarAddress":"mailto:attendee@example.com"}]});
        assert_eq!(participant(&event, &identities).unwrap(), "attendee~1key");
        assert!(
            participant(
                &event,
                &json!({"list":[{"calendarAddress":"mailto:organizer@example.com"}]})
            )
            .is_err()
        );
        assert!(
            participant(
                &event,
                &json!({"list":[{"calendarAddress":"mailto:foreign@example.com"}]})
            )
            .is_err()
        );
        event["isOrigin"] = json!(true);
        assert!(participant(&event, &identities).is_err());
    }

    #[test]
    fn ambiguous_alias_participants_fail_closed() {
        let event = json!({"isOrigin":false, "participants": {
            "one":{"calendarAddress":"mailto:attendee@example.com"},
            "two":{"calendarAddress":"mailto:alias@example.com"}}});
        let identities = json!({"list":[{"calendarAddress":"mailto:attendee@example.com"},
            {"calendarAddress":"mailto:alias@example.com"}]});
        assert!(participant(&event, &identities).is_err());
    }
}
