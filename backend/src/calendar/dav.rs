//! Native `CalDAV` export. Calendar collections are discovered, then confined to
//! the bound personal namespace; the raw iCalendar stream is returned unchanged.
//!
//! Multistatus parsing is shared with the contact export in `crate::dav`.

use serde_json::Value;

use crate::dav::{
    CAL, DAV, elements, escape, invalid_response, one, property, responses, text, xml,
};
use crate::error::{AppError, AppResult};
use crate::jmap::{DavNamespace, UserJmap, dav_segment};

/// Upper bound for the number of native calendar collections scanned for a UID.
const MAX_CALENDARS: usize = 100;
/// The native decoder owns the parse; this only bounds the DAV body before it.
const MAX_EXPORT_BYTES: usize = 1024 * 1024;

fn propfind(properties: &str) -> String {
    format!(
        "<D:propfind xmlns:D=\"DAV:\" xmlns:C=\"{CAL}\"><D:prop>{properties}</D:prop></D:propfind>"
    )
}

/// A `calendar-query` filtered to one UID, returning the resource href and
/// `ETag`. The body is fetched separately by native GET, so no XML CDATA
/// normalisation can alter the iCalendar stream.
fn report(uid: &str) -> AppResult<String> {
    let uid = escape(uid)?;
    Ok(format!(
        "<C:calendar-query xmlns:D=\"DAV:\" xmlns:C=\"{CAL}\"><D:prop><D:getetag/><D:resourcetype/></D:prop><C:filter><C:comp-filter name=\"VCALENDAR\"><C:comp-filter name=\"VEVENT\"><C:prop-filter name=\"UID\"><C:text-match collation=\"i;octet\" match-type=\"equals\">{uid}</C:text-match></C:prop-filter></C:comp-filter></C:comp-filter></C:filter></C:calendar-query>"
    ))
}

/// Confirm the caller's principal and its calendar home in the native namespace.
/// Shared homes returned by assisted discovery are never requested.
async fn discover(jmap: &UserJmap) -> AppResult<Vec<String>> {
    let username = dav_segment(&jmap.account_binding().username);
    let expected_principal = format!("/dav/pal/{username}/");
    let expected_home = format!("/dav/cal/{username}/");
    let bytes = jmap
        .dav_method(
            DavNamespace::Calendar,
            "PROPFIND",
            "/dav/cal/",
            "0",
            propfind("<D:current-user-principal/>"),
        )
        .await?;
    let doc = xml(&bytes)?;
    let items = responses(&doc)?;
    if items.len() != 1 || text(one(items[0], DAV, "href")?)? != "/dav/cal/" {
        return Err(invalid_response());
    }
    let principal =
        property(items[0], DAV, "current-user-principal")?.ok_or_else(invalid_response)?;
    if text(one(principal, DAV, "href")?)? != expected_principal {
        return Err(AppError::Forbidden);
    }
    let bytes = jmap
        .dav_method(
            DavNamespace::Calendar,
            "PROPFIND",
            &expected_principal,
            "0",
            propfind("<C:calendar-home-set/>"),
        )
        .await?;
    let doc = xml(&bytes)?;
    let items = responses(&doc)?;
    if items.len() != 1 || text(one(items[0], DAV, "href")?)? != expected_principal {
        return Err(invalid_response());
    }
    let homes = property(items[0], CAL, "calendar-home-set")?.ok_or_else(invalid_response)?;
    let mut own = 0;
    for node in elements(homes) {
        if !node.has_tag_name((DAV, "href")) {
            return Err(invalid_response());
        }
        let href = text(node)?;
        if !crate::jmap::safe_dav_path(&href) {
            return Err(invalid_response());
        }
        if href == expected_home {
            own += 1;
        }
    }
    if own != 1 {
        return Err(AppError::Forbidden);
    }
    let bytes = jmap
        .dav_method(
            DavNamespace::Calendar,
            "PROPFIND",
            &expected_home,
            "1",
            propfind("<D:resourcetype/>"),
        )
        .await?;
    let doc = xml(&bytes)?;
    let items = responses(&doc)?;
    if items.len() > MAX_CALENDARS + 1 {
        return Err(AppError::invalid(
            "calendar.export_limit",
            "Export supports at most 100 calendars",
        ));
    }
    let mut calendars = Vec::new();
    let mut home_seen = false;
    for response in items {
        let href = text(one(response, DAV, "href")?)?;
        if href == expected_home {
            home_seen = true;
            continue;
        }
        let relative = href
            .strip_prefix(&expected_home)
            .ok_or(AppError::Forbidden)?;
        if !relative.ends_with('/')
            || relative.trim_end_matches('/').contains('/')
            || relative == "/"
        {
            return Err(AppError::Forbidden);
        }
        let resource = property(response, DAV, "resourcetype")?.ok_or_else(invalid_response)?;
        if elements(resource).any(|node| node.has_tag_name((CAL, "calendar"))) {
            calendars.push(href);
        }
    }
    if !home_seen || calendars.is_empty() {
        return Err(invalid_response());
    }
    Ok(calendars)
}

fn export_changed() -> AppError {
    AppError::conflict(
        "calendar.export_changed",
        "The event changed during export; refresh the calendar before trying again",
    )
}

pub(crate) async fn export(jmap: &UserJmap, id: &str) -> AppResult<Vec<u8>> {
    let (event, state) = super::native_event(jmap, id).await?;
    let uid = match event.get("uid") {
        Some(Value::String(uid)) if !uid.is_empty() => uid.as_str(),
        None | Some(Value::Null | Value::String(_)) => {
            return Err(AppError::conflict(
                "calendar.export_uid_missing",
                "This event has no native UID and cannot be exported safely",
            ));
        }
        Some(_) => return Err(invalid_response()),
    };
    // Check native read rights before DAV discovery. Discovery stays confined to
    // the personal home; an event available only elsewhere is an explicit scope error.
    let memberships = event["calendarIds"]
        .as_object()
        .filter(|ids| !ids.is_empty() && ids.len() <= MAX_CALENDARS)
        .ok_or_else(invalid_response)?;
    for (calendar, value) in memberships {
        if value != &Value::Bool(true) {
            return Err(invalid_response());
        }
        if !super::calendar(jmap, calendar)
            .await?
            .my_rights
            .may_read_items
        {
            return Err(AppError::Forbidden);
        }
    }
    let calendars = discover(jmap).await?;
    let query = report(uid)?;
    let mut found = None;
    for calendar in calendars {
        let bytes = jmap
            .dav_method(
                DavNamespace::Calendar,
                "REPORT",
                &calendar,
                "1",
                query.clone(),
            )
            .await?;
        let doc = xml(&bytes)?;
        let items = responses(&doc)?;
        if items.len() > 1 {
            return Err(AppError::conflict(
                "calendar.export_ambiguous",
                "More than one native event matches this UID",
            ));
        }
        for response in items {
            let href = text(one(response, DAV, "href")?)?;
            let relative = href.strip_prefix(&calendar).ok_or(AppError::Forbidden)?;
            if relative.is_empty() || relative.contains('/') {
                return Err(AppError::Forbidden);
            }
            property(response, DAV, "getetag")?.ok_or_else(invalid_response)?;
            // Fetch the raw resource; the media type is asserted at the boundary.
            // Native parsing below is the sole identity check.
            let data = jmap
                .dav_get(DavNamespace::Calendar, &href, "text/calendar")
                .await?;
            if data.len() > MAX_EXPORT_BYTES {
                return Err(AppError::invalid(
                    "calendar.export_limit",
                    "The native event exceeds 1 MiB",
                ));
            }
            let parsed = super::import::parse_event(jmap, data.clone()).await?;
            if parsed.len() != 1 || parsed[0]["uid"].as_str() != Some(uid) {
                return Err(invalid_response());
            }
            if found.replace(data).is_some() {
                return Err(AppError::conflict(
                    "calendar.export_ambiguous",
                    "More than one native event matches this UID",
                ));
            }
        }
    }
    let bytes = found.ok_or_else(|| {
        AppError::invalid(
            "calendar.export_scope",
            "Export is available only for events in the authenticated user's calendar home",
        )
    })?;
    // Bind the result to the requested JMAP object and its collection state.
    let (readback, readback_state) = match super::native_event(jmap, id).await {
        Err(AppError::NotFound(_)) => return Err(export_changed()),
        result => result?,
    };
    if readback != event || readback_state != state {
        return Err(export_changed());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_query_uses_only_pinned_native_report_elements() {
        let request = report("event@example.org").unwrap();
        let doc = roxmltree::Document::parse(&request).unwrap();
        let children: Vec<_> = elements(doc.root_element())
            .map(|node| node.tag_name().name())
            .collect();
        // CalendarQuery has properties, filters and timezone, not the CardDAV limit field.
        assert_eq!(children, ["prop", "filter"]);
    }

    #[test]
    fn calendar_report_filters_by_uid_and_escapes_it() {
        let query = report("a&b").unwrap();
        assert!(query.contains("comp-filter name=\"VCALENDAR\""));
        assert!(query.contains("comp-filter name=\"VEVENT\""));
        assert!(query.contains("prop-filter name=\"UID\""));
        assert!(query.contains("a&amp;b"));
        assert!(report("x\u{7}").is_err());
    }
}
