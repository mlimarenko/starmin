//! Native `CardDAV` export. Hrefs are discovered, then confined to the bound personal namespace.
//!
//! Multistatus parsing is shared with the calendar export in `crate::dav`.

use serde_json::Value;

use crate::dav::{
    CARD, DAV, elements, escape, invalid_response, one, property, responses, text, xml,
};
use crate::error::{AppError, AppResult};
use crate::jmap::{DavNamespace, UserJmap, dav_segment};

const MAX_BOOKS: usize = 100;

fn propfind(properties: &str) -> String {
    format!(
        "<D:propfind xmlns:D=\"DAV:\" xmlns:C=\"{CARD}\"><D:prop>{properties}</D:prop></D:propfind>"
    )
}

fn report(uid: &str) -> AppResult<String> {
    let uid = escape(uid)?;
    Ok(format!(
        "<C:addressbook-query xmlns:D=\"DAV:\" xmlns:C=\"{CARD}\"><D:prop><D:getetag/><C:address-data/></D:prop><C:filter><C:prop-filter name=\"UID\"><C:text-match collation=\"i;octet\" match-type=\"equals\">{uid}</C:text-match></C:prop-filter></C:filter><C:limit><C:nresults>2</C:nresults></C:limit></C:addressbook-query>"
    ))
}

async fn discover(jmap: &UserJmap) -> AppResult<Vec<String>> {
    let username = dav_segment(&jmap.account_binding().username);
    let expected_principal = format!("/dav/pal/{username}/");
    let expected_home = format!("/dav/card/{username}/");
    let bytes = jmap
        .dav_method(
            DavNamespace::Card,
            "PROPFIND",
            "/dav/card/",
            "0",
            propfind("<D:current-user-principal/>"),
        )
        .await?;
    let doc = xml(&bytes)?;
    let items = responses(&doc)?;
    if items.len() != 1 || text(one(items[0], DAV, "href")?)? != "/dav/card/" {
        return Err(invalid_response());
    }
    let principal =
        property(items[0], DAV, "current-user-principal")?.ok_or_else(invalid_response)?;
    let principal = text(one(principal, DAV, "href")?)?;
    if principal != expected_principal {
        return Err(AppError::Forbidden);
    }
    let bytes = jmap
        .dav_method(
            DavNamespace::Card,
            "PROPFIND",
            &principal,
            "0",
            propfind("<C:addressbook-home-set/>"),
        )
        .await?;
    let doc = xml(&bytes)?;
    let items = responses(&doc)?;
    if items.len() != 1 || text(one(items[0], DAV, "href")?)? != expected_principal {
        return Err(invalid_response());
    }
    let homes = property(items[0], CARD, "addressbook-home-set")?.ok_or_else(invalid_response)?;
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
        // Native assisted discovery also returns shared homes; never request them.
    }
    if own != 1 {
        return Err(AppError::Forbidden);
    }
    let bytes = jmap
        .dav_method(
            DavNamespace::Card,
            "PROPFIND",
            &expected_home,
            "1",
            propfind("<D:resourcetype/>"),
        )
        .await?;
    let doc = xml(&bytes)?;
    let items = responses(&doc)?;
    if items.len() > MAX_BOOKS + 1 {
        return Err(AppError::invalid(
            "contact.export_limit",
            "Export supports at most 100 address books",
        ));
    }
    let mut books = Vec::new();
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
        if elements(resource).any(|node| node.has_tag_name((CARD, "addressbook"))) {
            books.push(href);
        }
    }
    if !home_seen || books.is_empty() {
        return Err(invalid_response());
    }
    Ok(books)
}

async fn export_snapshot(jmap: &UserJmap, id: &str) -> AppResult<(Value, String)> {
    let (card, state) = super::get_card(jmap, id).await?;
    let state = state
        .filter(|state| !state.is_empty())
        .ok_or_else(|| AppError::upstream("Contact export snapshot state is missing"))?;
    Ok((card, state))
}

fn export_changed() -> AppError {
    AppError::conflict(
        "contact.export_changed",
        "The contact changed during export; refresh contacts before trying again",
    )
}

pub(crate) async fn export(jmap: &UserJmap, id: &str) -> AppResult<Vec<u8>> {
    let (card, state) = export_snapshot(jmap, id).await?;
    if card["id"] != id {
        return Err(invalid_response());
    }
    let uid = match card.get("uid") {
        Some(Value::String(uid)) if !uid.is_empty() => uid.as_str(),
        None | Some(Value::Null | Value::String(_)) => {
            return Err(AppError::conflict(
                "contact.export_uid_missing",
                "This contact has no native UID and cannot be exported safely",
            ));
        }
        Some(_) => return Err(invalid_response()),
    };
    let memberships = card["addressBookIds"]
        .as_object()
        .filter(|books| !books.is_empty() && books.len() <= MAX_BOOKS)
        .ok_or_else(invalid_response)?;
    for (book, value) in memberships {
        if value != &Value::Bool(true) || super::get_address_book(jmap, book).await?.id != *book {
            return Err(AppError::Forbidden);
        }
    }
    let books = discover(jmap).await?;
    let query = report(uid)?;
    let mut found = None;
    for book in books {
        let bytes = jmap
            .dav_method(DavNamespace::Card, "REPORT", &book, "1", query.clone())
            .await?;
        let doc = xml(&bytes)?;
        let items = responses(&doc)?;
        if items.len() > 1 {
            return Err(AppError::conflict(
                "contact.export_ambiguous",
                "More than one native card matches this UID",
            ));
        }
        for response in items {
            let href = text(one(response, DAV, "href")?)?;
            let relative = href.strip_prefix(&book).ok_or(AppError::Forbidden)?;
            if relative.is_empty() || relative.contains('/') {
                return Err(AppError::Forbidden);
            }
            let data =
                text(property(response, CARD, "address-data")?.ok_or_else(invalid_response)?)?;
            property(response, DAV, "getetag")?.ok_or_else(invalid_response)?;
            if data.len() > super::MAX_IMPORT_BYTES {
                return Err(AppError::invalid(
                    "contact.export_limit",
                    "The native vCard exceeds 1 MiB",
                ));
            }
            if super::import_frames(&data).is_none_or(|frames| frames.len() != 1) {
                return Err(invalid_response());
            }
            // Verify exact identity through native decoding, never substring or local vCard parsing.
            let parsed = super::parse_vcard(jmap, data.as_bytes().to_vec()).await?;
            if parsed["uid"].as_str() != Some(uid) {
                return Err(invalid_response());
            }
            if found.replace(data.into_bytes()).is_some() {
                return Err(AppError::conflict(
                    "contact.export_ambiguous",
                    "More than one native card matches this UID",
                ));
            }
        }
    }
    let bytes = found.ok_or(AppError::NotFound("native contact export"))?;
    // A UID can move to another card during DAV lookup. Bind the result to the
    // requested JMAP object and its collection state, including unrepresented metadata.
    let (readback, readback_state) = match export_snapshot(jmap, id).await {
        Err(AppError::NotFound(_)) => return Err(export_changed()),
        result => result?,
    };
    if readback != card || readback_state != state {
        return Err(export_changed());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(properties: &str) -> String {
        format!(
            "<D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"{CARD}\"><D:response><D:href>/dav/card/person/book/contact.vcf</D:href>{properties}</D:response></D:multistatus>"
        )
    }

    /// Contact-specific: the failed propstat does not supply a success property,
    /// and text and CDATA children concatenate to the native payload.
    #[test]
    fn address_data_is_read_only_from_a_successful_propstat_with_cdata() {
        let body = document(
            "<D:propstat><D:prop><C:address-data/></D:prop><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat><D:propstat><D:prop><D:getetag>etag</D:getetag></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>",
        );
        let doc = xml(body.as_bytes()).unwrap();
        let response = responses(&doc).unwrap()[0];
        assert!(property(response, CARD, "address-data").unwrap().is_none());
        assert!(property(response, DAV, "getetag").unwrap().is_some());
        let body = document(
            "<D:propstat><D:prop><D:address-data>wrong namespace</D:address-data><C:address-data>a&amp;b<!--ignored--><![CDATA[<uid>]]></C:address-data></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>",
        );
        let doc = xml(body.as_bytes()).unwrap();
        let node = property(responses(&doc).unwrap()[0], CARD, "address-data")
            .unwrap()
            .unwrap();
        assert_eq!(text(node).unwrap(), "a&b<uid>");
    }
}
