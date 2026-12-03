//! Server-side sanitization of HTML message bodies.
//!
//! A message body is hostile input: it may carry scripts, event handlers, forms, iframes or
//! remote resources that would leak the reader to the sender. The body is cleaned here, before
//! it is stored in the API response; the web UI renders the result in a sandboxed iframe as a
//! second layer.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

/// Remove everything dangerous from an HTML body and force links to open safely:
/// no scripts, event handlers, forms, iframes or remote resources (`src`, `srcset`,
/// `background`, CSS `url()`), no `cid:` images. Links keep `rel="noopener noreferrer"`
/// and `target="_blank"`.
///
/// Images lose every source: remote and `cid:` sources must not be fetched, and inline
/// images are offered to the reader as downloadable attachments instead.
pub(crate) fn sanitize_html(input: &str) -> String {
    ammonia::Builder::default()
        .link_rel(Some("noopener noreferrer"))
        .set_tag_attribute_value("a", "target", "_blank")
        .attribute_filter(strip_remote)
        .clean(input)
        .to_string()
}

/// Images are either owner-resolved CID URLs or explicitly opted-in HTTPS resources.
/// No arbitrary relative URL from a message is admitted into the application origin.
pub(crate) fn sanitize_mail_html(
    input: &str,
    inline: &BTreeMap<String, String>,
    remote: bool,
) -> String {
    let inline = inline.clone();
    ammonia::Builder::default()
        .url_schemes(HashSet::from(["https", "http", "mailto", "cid"]))
        .link_rel(Some("noopener noreferrer"))
        .set_tag_attribute_value("a", "target", "_blank")
        .attribute_filter(move |element, attribute, value| {
            if attribute == "src" && element == "img" {
                if let Some(cid) = value.strip_prefix("cid:") {
                    return inline.get(cid).map(|url| Cow::Owned(url.clone()));
                }
                return (remote
                    && url::Url::parse(value).is_ok_and(|url| {
                        url.scheme() == "https"
                            && url.username().is_empty()
                            && url.password().is_none()
                    }))
                .then_some(Cow::Borrowed(value));
            }
            if attribute == "href" && value.to_ascii_lowercase().starts_with("cid:") {
                return None;
            }
            strip_remote(element, attribute, value)
        })
        .clean(input)
        .to_string()
}

/// Attribute-level filter: drop every source that could fetch a remote or inline resource.
fn strip_remote<'u>(_element: &str, attribute: &str, value: &'u str) -> Option<Cow<'u, str>> {
    match attribute.to_ascii_lowercase().as_str() {
        "src" | "srcset" | "background" => None,
        "style" if value.to_ascii_lowercase().contains("url(") => None,
        _ => Some(Cow::Borrowed(value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_images_require_owner_mapping_or_explicit_remote_opt_in() {
        let inline = BTreeMap::from([(
            "known@example.org".into(),
            "/api/v1/mail/messages/m/parts/b".into(),
        )]);
        let input = "<img src=\"cid:known@example.org\"><img src=\"cid:foreign@example.org\"><img src=\"/api/private\"><img src=\"https://example.org/image.png\" srcset=\"https://example.org/other.png\">";
        let private = sanitize_mail_html(input, &inline, false);
        assert!(
            private.contains("/api/v1/mail/messages/m/parts/b"),
            "{private}"
        );
        assert!(!private.contains("foreign"));
        assert!(!private.contains("/api/private"));
        assert!(!private.contains("https://"));
        let allowed = sanitize_mail_html(input, &inline, true);
        assert!(allowed.contains("https://example.org/image.png"));
        assert!(!allowed.contains("srcset"));
    }

    #[test]
    fn script_is_removed() {
        let clean = sanitize_html("<p>hi</p><script>alert(1)</script>");
        assert_eq!(clean, "<p>hi</p>");
    }

    #[test]
    fn event_handler_is_removed() {
        let clean =
            sanitize_html("<img src=\"https://example.com/x.png\" onerror=\"alert(1)\" alt=\"x\">");
        assert!(!clean.contains("onerror"), "{clean}");
        assert!(!clean.contains("alert"), "{clean}");
    }

    #[test]
    fn remote_image_is_stripped() {
        let clean = sanitize_html(
            "<img src=\"https://tracker.example.com/open.png\" srcset=\"https://cdn.example.com/x.png 2x\" alt=\"logo\">",
        );
        assert!(!clean.contains("http"), "{clean}");
        assert!(!clean.contains("src"), "{clean}");
        assert!(clean.contains("alt=\"logo\""), "{clean}");
    }

    #[test]
    fn cid_image_is_stripped() {
        let clean = sanitize_html("<img src=\"cid:part1@example.org\" alt=\"inline\">");
        assert!(!clean.contains("cid:"), "{clean}");
        assert!(!clean.contains("src"), "{clean}");
    }

    #[test]
    fn css_url_is_stripped() {
        let clean =
            sanitize_html("<div style=\"background:url(https://tracker.example.com/x)\">a</div>");
        assert!(!clean.contains("url("), "{clean}");
        assert!(!clean.contains("tracker.example.com"), "{clean}");
    }

    #[test]
    fn form_and_iframe_are_stripped() {
        let clean = sanitize_html(
            "<form action=\"https://example.com/steal\"><input name=\"pw\"></form><iframe src=\"https://example.com\"></iframe>",
        );
        assert!(!clean.contains("form"), "{clean}");
        assert!(!clean.contains("input"), "{clean}");
        assert!(!clean.contains("iframe"), "{clean}");
    }

    #[test]
    fn javascript_link_is_stripped() {
        let clean = sanitize_html("<a href=\"javascript:alert(1)\">click</a>");
        assert!(!clean.contains("javascript:"), "{clean}");
    }

    #[test]
    fn links_open_safely() {
        let clean = sanitize_html("<a href=\"https://example.org/docs\">docs</a>");
        assert!(
            clean.contains("href=\"https://example.org/docs\""),
            "{clean}"
        );
        assert!(clean.contains("rel=\"noopener noreferrer\""), "{clean}");
        assert!(clean.contains("target=\"_blank\""), "{clean}");
    }
}
