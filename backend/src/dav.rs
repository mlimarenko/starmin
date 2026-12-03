//! Shared `WebDAV`, `CardDAV` and `CalDAV` multistatus parsing.
//!
//! Both the native contact export (`contacts::dav`) and the native calendar
//! export (`calendar::dav`) speak the same DAV protocol: a `PROPFIND` or
//! `REPORT` returns a `<D:multistatus>` whose every property must occur exactly
//! once in a successful `propstat`. Parsing lives here so the two domain
//! surfaces share one canonical, fail-closed implementation instead of two
//! copies. Wire contract: Stalwart v0.16.24.

use std::collections::BTreeSet;

use roxmltree::{Document, Node, ParsingOptions};

use crate::error::{AppError, AppResult};

pub(crate) const DAV: &str = "DAV:";
pub(crate) const CARD: &str = "urn:ietf:params:xml:ns:carddav";
pub(crate) const CAL: &str = "urn:ietf:params:xml:ns:caldav";

pub(crate) fn invalid_response() -> AppError {
    AppError::upstream("DAV returned an invalid or incomplete response")
}

pub(crate) fn xml(bytes: &[u8]) -> AppResult<Document<'_>> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid_response())?;
    let document = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 100_000,
            ..ParsingOptions::default()
        },
    )
    .map_err(|_| invalid_response())?;
    if !document.root_element().has_tag_name((DAV, "multistatus")) {
        return Err(invalid_response());
    }
    Ok(document)
}

pub(crate) fn elements<'a, 'b>(node: Node<'a, 'b>) -> impl Iterator<Item = Node<'a, 'b>> {
    node.children().filter(Node::is_element)
}

pub(crate) fn one<'a, 'b>(
    node: Node<'a, 'b>,
    namespace: &str,
    name: &str,
) -> AppResult<Node<'a, 'b>> {
    let mut nodes = elements(node).filter(|child| child.has_tag_name((namespace, name)));
    let value = nodes.next().ok_or_else(invalid_response)?;
    if nodes.next().is_some() {
        return Err(invalid_response());
    }
    Ok(value)
}

/// Element text; roxmltree concatenates text and CDATA children, so native
/// `CData` bodies (iCalendar/vCard payloads) are read verbatim.
pub(crate) fn text(node: Node<'_, '_>) -> AppResult<String> {
    if elements(node).next().is_some() {
        return Err(invalid_response());
    }
    Ok(node
        .children()
        .filter(Node::is_text)
        .filter_map(|child| child.text())
        .collect())
}

pub(crate) fn status(node: Node<'_, '_>) -> AppResult<u16> {
    let value = text(node)?;
    let parts: Vec<_> = value.split_whitespace().collect();
    if parts.len() < 2 || !matches!(parts[0], "HTTP/1.1" | "HTTP/1.0" | "HTTP/2") {
        return Err(invalid_response());
    }
    parts[1]
        .parse::<u16>()
        .ok()
        .filter(|code| (100..600).contains(code))
        .ok_or_else(invalid_response)
}

/// A property must occur exactly once, in a successful propstat. Failed siblings do not supply it.
pub(crate) fn property<'a, 'b>(
    response: Node<'a, 'b>,
    namespace: &str,
    name: &str,
) -> AppResult<Option<Node<'a, 'b>>> {
    let mut found = None;
    let mut seen = false;
    let mut count = 0;
    for propstat in elements(response).filter(|node| node.has_tag_name((DAV, "propstat"))) {
        count += 1;
        let code = status(one(propstat, DAV, "status")?)?;
        let prop = one(propstat, DAV, "prop")?;
        for item in elements(prop).filter(|node| node.has_tag_name((namespace, name))) {
            if seen {
                return Err(invalid_response());
            }
            seen = true;
            if code == 200 {
                found = Some(item);
            }
        }
    }
    if count == 0 {
        return Err(invalid_response());
    }
    Ok(found)
}

/// Every top-level `<D:response>` with a unique, safe href; hrefs are returned
/// alongside the node so callers can bind them to a confined collection.
pub(crate) fn responses<'a, 'b>(document: &'a Document<'b>) -> AppResult<Vec<Node<'a, 'b>>> {
    let mut out = Vec::new();
    let mut hrefs = BTreeSet::new();
    for node in elements(document.root_element()) {
        if !node.has_tag_name((DAV, "response")) {
            return Err(invalid_response());
        }
        if elements(node).any(|child| child.has_tag_name((DAV, "status"))) {
            return Err(invalid_response());
        }
        let href = text(one(node, DAV, "href")?)?;
        if !crate::jmap::safe_dav_path(&href) || !hrefs.insert(href) {
            return Err(invalid_response());
        }
        out.push(node);
    }
    Ok(out)
}

/// Escape a value for an XML element body or attribute, rejecting control characters.
pub(crate) fn escape(value: &str) -> AppResult<String> {
    if value.chars().any(|ch| {
        !matches!(ch, '\t' | '\n' | '\r') && (ch < ' ' || matches!(ch, '\u{fffe}' | '\u{ffff}'))
    }) {
        return Err(invalid_response());
    }
    Ok(value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_rejects_dtd_entities_truncation_and_wrong_namespace() {
        for input in [
            "<!DOCTYPE multistatus [<!ENTITY hidden 'private'>]><D:multistatus xmlns:D='DAV:'>&hidden;</D:multistatus>",
            "<D:multistatus xmlns:D='DAV:'>&unknown;</D:multistatus>",
            "<D:multistatus xmlns:D='DAV:'>",
            "<D:multistatus xmlns:D='urn:wrong'/>",
        ] {
            assert!(xml(input.as_bytes()).is_err(), "must reject unsafe XML");
        }
    }

    fn document(properties: &str) -> String {
        format!(
            "<D:multistatus xmlns:D=\"{DAV}\" xmlns:C=\"{CARD}\"><D:response><D:href>/dav/card/person/book/contact.vcf</D:href>{properties}</D:response></D:multistatus>"
        )
    }

    #[test]
    fn namespaces_statuses_entities_and_duplicate_properties_are_checked() {
        // A property in a failed propstat is not supplied; one in a successful
        // propstat is; the same property in both is rejected as ambiguous.
        let body = document(
            "<D:propstat><D:prop><C:address-data/></D:prop><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat><D:propstat><D:prop><D:getetag>etag</D:getetag></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>",
        );
        let doc = xml(body.as_bytes()).unwrap();
        let response = responses(&doc).unwrap()[0];
        assert!(property(response, CARD, "address-data").unwrap().is_none());
        assert!(property(response, DAV, "getetag").unwrap().is_some());

        let body = document(
            "<D:propstat><D:prop><C:address-data>card</C:address-data></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>",
        );
        let doc = xml(body.as_bytes()).unwrap();
        let response = responses(&doc).unwrap()[0];
        assert_eq!(
            text(property(response, CARD, "address-data").unwrap().unwrap()).unwrap(),
            "card"
        );

        for properties in [
            "<D:propstat><D:prop/><D:status>200</D:status></D:propstat>",
            "<D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat>",
            "<D:propstat><D:prop><C:address-data>a</C:address-data><C:address-data>b</C:address-data></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>",
            "<D:propstat><D:prop><C:address-data>a</C:address-data></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat><D:propstat><D:prop><C:address-data>b</C:address-data></D:prop><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat>",
        ] {
            let body = document(properties);
            let doc = xml(body.as_bytes()).unwrap();
            let response = responses(&doc).unwrap()[0];
            assert!(
                property(response, CARD, "address-data").is_err(),
                "must reject {properties}"
            );
        }
    }

    #[test]
    fn duplicate_hrefs_and_non_multistatus_are_rejected() {
        let body = format!(
            "<D:multistatus xmlns:D=\"{DAV}\"><D:response><D:href>/a</D:href></D:response><D:response><D:href>/a</D:href></D:response></D:multistatus>"
        );
        let doc = xml(body.as_bytes()).unwrap();
        assert!(responses(&doc).is_err());
        assert!(xml(b"<not-multistatus/>").is_err());
        assert!(xml(b"not xml").is_err());
    }

    /// XML normalizes line endings in character data (including CDATA), so a
    /// REPORT body cannot carry byte-exact iCalendar; the calendar export fetches
    /// the raw resource with a native GET instead.
    #[test]
    fn cdata_payload_is_read_with_xml_line_endings() {
        let body = format!(
            "<D:multistatus xmlns:D=\"{DAV}\" xmlns:A=\"{CAL}\"><D:response><D:href>/dav/cal/person/default/e.ics</D:href><D:propstat><D:prop><A:calendar-data><![CDATA[BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n]]></A:calendar-data></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"
        );
        let doc = xml(body.as_bytes()).unwrap();
        let response = responses(&doc).unwrap()[0];
        assert_eq!(
            text(property(response, CAL, "calendar-data").unwrap().unwrap()).unwrap(),
            "BEGIN:VCALENDAR\nEND:VCALENDAR\n"
        );
    }

    #[test]
    fn escape_rejects_control_characters() {
        assert!(escape("plain").is_ok());
        assert!(escape("a\u{7}").is_err());
    }
}
