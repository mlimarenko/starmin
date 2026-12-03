//! Transfer tests exercise the real bearer transport against a loopback native boundary.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::{
    Json, Router,
    routing::{any, get, post},
};
use serde_json::{Value, json};

use super::*;
use crate::jmap::{CORE, JmapTransport, MAIL};

#[derive(Default)]
enum Acknowledgement {
    #[default]
    Complete,
    Omitted,
    ReadbackMissing,
}

#[derive(Default)]
struct Fixture {
    parsed: VecDeque<Option<Value>>,
    contact_get_responses: VecDeque<Value>,
    cards: HashMap<String, Value>,
    calls: Vec<Value>,
    uploads: usize,
    dav: VecDeque<(String, String, u16, String)>,
    dav_calls: Vec<(String, String, String)>,
    reject_index: Option<String>,
    acknowledgement: Acknowledgement,
    wrong_account: bool,
    book_missing: bool,
}

type Shared = Arc<Mutex<Fixture>>;

fn bearer(headers: &HeaderMap) {
    let authorization = headers.get("authorization").unwrap().to_str().unwrap();
    assert!(authorization.starts_with("Bearer "));
    assert!(headers.get("cookie").is_none());
}

async fn session(headers: HeaderMap) -> Json<Value> {
    bearer(&headers);
    Json(json!({
        "username":"person@example.com", "capabilities":{CORE:{},MAIL:{},CONTACTS:{}},
        "primaryAccounts":{MAIL:"mail",CONTACTS:"contacts"},
        "accounts":{"mail":{"isPersonal":true,"accountCapabilities":{MAIL:{}}},
            "contacts":{"isPersonal":true,"accountCapabilities":{CONTACTS:{}}},
            "shared":{"isPersonal":false,"accountCapabilities":{CONTACTS:{}}}},
        "apiUrl":"/jmap/", "downloadUrl":"/blob/{accountId}/{blobId}/{name}?type={type}",
        "uploadUrl":"/upload/{accountId}/"
    }))
}

async fn upload(
    State(shared): State<Shared>,
    headers: HeaderMap,
    bytes: axum::body::Bytes,
) -> Json<Value> {
    bearer(&headers);
    assert_eq!(headers["content-type"], "text/vcard");
    assert!(bytes.len() <= MAX_IMPORT_BYTES);
    let mut fixture = shared.lock().unwrap();
    fixture.uploads += 1;
    Json(json!({"accountId":"contacts","blobId":format!("blob{}",fixture.uploads)}))
}

async fn call(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> Json<Value> {
    bearer(&headers);
    let mut fixture = shared.lock().unwrap();
    fixture.calls.push(request.clone());
    let tuple = &request["methodCalls"][0];
    let method = tuple[0].as_str().unwrap();
    let args = &tuple[1];
    assert_eq!(args["accountId"], "contacts");
    let mut result = match method {
        "AddressBook/get" => {
            let id = args["ids"][0].as_str().unwrap();
            if fixture.book_missing {
                json!({"list":[],"notFound":[id]})
            } else {
                json!({"list":[{"id":id,"name":"Personal"}],"notFound":[]})
            }
        }
        "ContactCard/parse" => {
            assert!(args.get("properties").is_none());
            let blob = args["blobIds"][0].as_str().unwrap();
            match fixture.parsed.pop_front().expect("expected native parse") {
                Some(card) => json!({"parsed":{blob:card},"notParsable":[],"notFound":[]}),
                None => json!({"parsed":{},"notParsable":[blob],"notFound":[]}),
            }
        }
        "ContactCard/set" => {
            assert!(args.get("update").is_none());
            assert!(args.get("destroy").is_none());
            let mut created = Map::new();
            let mut failed = Map::new();
            for (key, value) in args["create"].as_object().unwrap() {
                if fixture.reject_index.as_ref() == Some(key) {
                    failed.insert(
                        key.clone(),
                        json!({"type":"invalidProperties","properties":["uid"],"description":"private native diagnostic"}),
                    );
                } else {
                    let id = format!("created-{key}");
                    let mut card = value.clone();
                    card["id"] = json!(id);
                    fixture.cards.insert(id.clone(), card);
                    if !matches!(fixture.acknowledgement, Acknowledgement::Omitted) {
                        created.insert(key.clone(), json!({"id":id}));
                    }
                }
            }
            json!({"created":created,"notCreated":failed})
        }
        "ContactCard/get" => {
            let id = args["ids"][0].as_str().unwrap();
            if let Some(response) = fixture.contact_get_responses.pop_front() {
                response
            } else if matches!(fixture.acknowledgement, Acknowledgement::ReadbackMissing) {
                json!({"list":[],"notFound":[id]})
            } else {
                json!({"list":[fixture.cards.get(id).unwrap()],"notFound":[],"state":"state"})
            }
        }
        _ => panic!("unexpected native method"),
    };
    result["accountId"] = json!(if fixture.wrong_account {
        "shared"
    } else {
        "contacts"
    });
    Json(json!({"methodResponses":[[method,result,"0"]]}))
}

async fn dav(
    State(shared): State<Shared>,
    headers: HeaderMap,
    request: axum::extract::Request,
) -> axum::response::Response {
    bearer(&headers);
    let path = request.uri().path().to_owned();
    let method = request.method().to_string();
    let depth = headers["depth"].to_str().unwrap().to_owned();
    let body = axum::body::to_bytes(request.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    let mut fixture = shared.lock().unwrap();
    fixture.dav_calls.push((path.clone(), depth, body));
    let (expected_path, expected_method, status, xml) =
        fixture.dav.pop_front().expect("unexpected DAV request");
    assert_eq!(path, expected_path);
    assert_eq!(method, expected_method);
    if status == 302 {
        (StatusCode::FOUND, [("location", "/must-not-follow")], xml).into_response()
    } else {
        (StatusCode::from_u16(status).unwrap(), xml).into_response()
    }
}

async fn setup(fixture: Fixture) -> (UserJmap, Shared, tokio::task::JoinHandle<()>) {
    let fixture = Arc::new(Mutex::new(fixture));
    let router = Router::new()
        .route("/jmap/session", get(session))
        .route("/jmap/", post(call))
        .route("/upload/contacts/", post(upload))
        .fallback(any(dav))
        .with_state(fixture.clone());
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let transport = JmapTransport::for_test_http(&crate::config::JmapSettings {
        base_url: format!("http://{address}").parse().unwrap(),
        connect_to: None,
    })
    .unwrap();
    let jmap = transport.bind("synthetic").await.unwrap();
    (jmap, fixture, server)
}

fn card(uid: &str) -> Value {
    json!({"@type":"Card","version":"1.0","uid":uid,"kind":"individual",
        "name":{"full":"Example","components":[{"kind":"given","value":"Example","phonetic":"example"}]},
        "emails":{"email":{"address":"person@example.com","contexts":{"work":true},"pref":2}},
        "media":{"photo":{"uri":"data:image/png;base64,AA==","kind":"photo"}},
        "organizations":{"org":{"name":"Example","units":[{"name":"Research"}]}},
        "created":"2024-01-01T00:00:00Z","updated":"2025-01-01T00:00:00Z",
        "vCardProps":[["x-example",{},"text","extension"]]})
}

fn file(count: usize) -> Vec<u8> {
    "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Example\r\nEND:VCARD\r\n"
        .repeat(count)
        .into_bytes()
}

#[tokio::test]
async fn native_import_bulk_preserves_metadata_and_reports_partial_creation() {
    let fixture = Fixture {
        parsed: VecDeque::from([Some(card("first")), Some(card("second"))]),
        reject_index: Some("1".into()),
        ..Fixture::default()
    };
    let (jmap, fixture, server) = setup(fixture).await;
    let result = import(&jmap, file(2), "book").await.unwrap();
    assert_eq!(result.created.len(), 1);
    assert_eq!(result.created[0].uid.as_deref(), Some("first"));
    assert_eq!(result.failed.len(), 1);
    assert_eq!(result.failed[0].index, 1);
    assert_eq!(result.failed[0].code, "contact.uid_exists");
    assert!(!result.failed[0].message.contains("private"));
    let fixture = fixture.lock().unwrap();
    let sets: Vec<_> = fixture
        .calls
        .iter()
        .filter(|request| request["methodCalls"][0][0] == "ContactCard/set")
        .collect();
    assert_eq!(sets.len(), 1);
    let mut expected = card("first");
    expected["addressBookIds"] = json!({"book":true});
    assert_eq!(sets[0]["methodCalls"][0][1]["create"]["0"], expected);
    assert_eq!(fixture.uploads, 2);
    server.abort();
}

#[tokio::test]
async fn native_import_invalid_card_and_duplicate_uid_are_not_successes() {
    let fixture = Fixture {
        parsed: VecDeque::from([Some(card("same")), None, Some(card("same"))]),
        ..Fixture::default()
    };
    let (jmap, _, server) = setup(fixture).await;
    let result = import(&jmap, file(3), "book").await.unwrap();
    assert_eq!(result.created.len(), 1);
    assert_eq!(
        result
            .failed
            .iter()
            .map(|item| (item.index, item.code.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, "contact.import_invalid"), (2, "contact.uid_exists")]
    );
    server.abort();
}

#[tokio::test]
async fn native_import_missing_ack_and_readback_report_uncertain_without_retry() {
    for missing_readback in [false, true] {
        let fixture = Fixture {
            parsed: VecDeque::from([Some(card("uid"))]),
            acknowledgement: if missing_readback {
                Acknowledgement::ReadbackMissing
            } else {
                Acknowledgement::Omitted
            },
            ..Fixture::default()
        };
        let (jmap, fixture, server) = setup(fixture).await;
        let result = import(&jmap, file(1), "book").await.unwrap();
        assert!(result.created.is_empty());
        assert_eq!(result.failed[0].code, "contact.import_uncertain");
        assert_eq!(
            fixture
                .lock()
                .unwrap()
                .calls
                .iter()
                .filter(|call| call["methodCalls"][0][0] == "ContactCard/set")
                .count(),
            1
        );
        server.abort();
    }
}

#[tokio::test]
async fn native_import_validates_book_bounds_and_parse_account() {
    let (jmap, fixture, server) = setup(Fixture {
        book_missing: true,
        ..Fixture::default()
    })
    .await;
    assert_eq!(
        import(&jmap, file(1), "foreign").await.unwrap_err().code(),
        "not_found"
    );
    assert_eq!(fixture.lock().unwrap().uploads, 0);
    server.abort();
    let (jmap, fixture, server) = setup(Fixture::default()).await;
    assert_eq!(
        import(&jmap, vec![b'x'; MAX_IMPORT_BYTES + 1], "book")
            .await
            .unwrap_err()
            .code(),
        "contact.import_too_large"
    );
    assert_eq!(
        import(&jmap, file(101), "book").await.unwrap_err().code(),
        "contact.import_too_many"
    );
    assert_eq!(fixture.lock().unwrap().uploads, 0);
    fixture.lock().unwrap().wrong_account = true;
    assert_eq!(
        import(&jmap, file(1), "book").await.unwrap_err().code(),
        "stalwart.unavailable"
    );
    server.abort();
}

#[tokio::test]
async fn native_import_rejects_invalid_book_id_before_any_native_call() {
    let (jmap, fixture, server) = setup(Fixture::default()).await;
    for id in [
        String::new(),
        "x".repeat(MAX_IMPORT_ADDRESS_BOOK_ID_BYTES + 1),
    ] {
        assert_eq!(
            import(&jmap, file(1), &id).await.unwrap_err().code(),
            "contact.invalid"
        );
    }
    let fixture = fixture.lock().unwrap();
    assert_eq!(fixture.calls.len(), 0);
    assert_eq!(fixture.uploads, 0);
    drop(fixture);
    server.abort();
}

#[tokio::test]
async fn native_import_accepts_exactly_the_decoded_byte_boundary() {
    let fixture = Fixture {
        parsed: VecDeque::from([Some(card("uid"))]),
        ..Fixture::default()
    };
    let (jmap, _, server) = setup(fixture).await;
    let prefix = "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:";
    let suffix = "\r\nEND:VCARD\r\n";
    let content = format!(
        "{prefix}{}{suffix}",
        "x".repeat(MAX_IMPORT_BYTES - prefix.len() - suffix.len())
    );
    assert_eq!(content.len(), MAX_IMPORT_BYTES);
    let result = import(&jmap, content.into_bytes(), "book").await.unwrap();
    assert_eq!(result.created.len(), 1);
    server.abort();
}

#[test]
fn native_import_rejects_server_fields_and_patch_injection() {
    for field in [
        "id",
        "accountId",
        "addressBookIds",
        "properties",
        "#accountId",
        "name/full",
        "blobId",
    ] {
        let mut value = card("uid");
        value[field] = json!("injected");
        assert_eq!(
            import_card(&value, "book").unwrap_err().code(),
            "contact.import_invalid"
        );
    }
    assert!(import_frames("BEGIN:VCARD\nEND:VCARD\ntrailing").is_none());
    assert!(import_frames("BEGIN:VCARD\nBEGIN:VCARD\nEND:VCARD\n").is_none());
}

const HOME: &str = "/dav/card/person%40example.com/";
const PRINCIPAL: &str = "/dav/pal/person%40example.com/";

fn multistatus(items: &str) -> String {
    format!(
        "<D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:carddav\">{items}</D:multistatus>"
    )
}

fn response(href: &str, properties: &str) -> String {
    format!(
        "<D:response><D:href>{href}</D:href><D:propstat><D:prop>{properties}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
    )
}

fn export_fixture(uid: &str, book_count: usize, card_data: &[&str]) -> Fixture {
    let mut owned = card(uid);
    owned["id"] = json!("contact");
    owned["addressBookIds"] = json!({"book":true});
    let mut fixture = Fixture {
        cards: HashMap::from([("contact".into(), owned)]),
        ..Fixture::default()
    };
    fixture.dav.push_back((
        "/dav/card/".into(),
        "PROPFIND".into(),
        207,
        multistatus(&response(
            "/dav/card/",
            &format!(
                "<D:current-user-principal><D:href>{PRINCIPAL}</D:href></D:current-user-principal>"
            ),
        )),
    ));
    fixture.dav.push_back((PRINCIPAL.into(),"PROPFIND".into(),207,
        multistatus(&response(PRINCIPAL,&format!("<C:addressbook-home-set><D:href>{HOME}</D:href><D:href>/dav/card/shared%40example.org/</D:href></C:addressbook-home-set>")))));
    let mut listing = response(HOME, "<D:resourcetype><D:collection/></D:resourcetype>");
    for index in 0..book_count {
        listing.push_str(&response(
            &format!("{HOME}book-{index}/"),
            "<D:resourcetype><D:collection/><C:addressbook/></D:resourcetype>",
        ));
    }
    fixture
        .dav
        .push_back((HOME.into(), "PROPFIND".into(), 207, multistatus(&listing)));
    for (index, data) in card_data.iter().enumerate() {
        let book = format!("{HOME}book-{index}/");
        let item = if data.is_empty() {
            String::new()
        } else {
            fixture.parsed.push_back(Some(card(uid)));
            response(
                &format!("{book}native.vcf"),
                &format!(
                    "<D:getetag>etag</D:getetag><C:address-data><![CDATA[{data}]]></C:address-data>"
                ),
            )
        };
        fixture
            .dav
            .push_back((book, "REPORT".into(), 207, multistatus(&item)));
    }
    fixture
}

#[tokio::test]
async fn native_export_reports_missing_uid_without_mutation_or_dav() {
    for uid in [None, Some(Value::Null), Some(json!(""))] {
        let mut fixture = export_fixture("uid", 0, &[]);
        let card = fixture.cards.get_mut("contact").unwrap();
        if let Some(uid) = uid {
            card["uid"] = uid;
        } else {
            card.as_object_mut().unwrap().remove("uid");
        }
        let (jmap, fixture, server) = setup(fixture).await;
        let error = export(&jmap, "contact").await.unwrap_err();
        assert_eq!(error.code(), "contact.export_uid_missing");
        assert_eq!(error.into_response().status(), StatusCode::CONFLICT);
        let fixture = fixture.lock().unwrap();
        assert_eq!(fixture.calls.len(), 1);
        assert_eq!(fixture.calls[0]["methodCalls"][0][0], "ContactCard/get");
        assert_eq!(fixture.uploads, 0);
        assert_eq!(fixture.dav_calls.len(), 0);
        assert_eq!(fixture.cards.len(), 1);
        drop(fixture);
        server.abort();
    }
}

#[tokio::test]
async fn native_export_rejects_a_malformed_uid_as_an_upstream_response() {
    let mut fixture = export_fixture("uid", 0, &[]);
    fixture.cards.get_mut("contact").unwrap()["uid"] = json!(42);
    let (jmap, fixture, server) = setup(fixture).await;
    let error = export(&jmap, "contact").await.unwrap_err();
    assert_eq!(error.code(), "stalwart.unavailable");
    assert_eq!(error.into_response().status(), StatusCode::BAD_GATEWAY);
    assert_eq!(fixture.lock().unwrap().dav_calls.len(), 0);
    server.abort();
}

#[tokio::test]
async fn native_export_discovers_only_own_books_and_escapes_exact_uid() {
    let uid = "a<&\"'uid";
    let data = "BEGIN:VCARD\nVERSION:4.0\nUID:a<&\"'uid\nFN:Example\nEND:VCARD\n";
    let (jmap, fixture, server) = setup(export_fixture(uid, 2, &["", data])).await;
    assert_eq!(export(&jmap, "contact").await.unwrap(), data.as_bytes());
    let fixture = fixture.lock().unwrap();
    assert_eq!(fixture.dav_calls.len(), 5);
    assert!(fixture.dav.is_empty());
    assert!(
        fixture
            .dav_calls
            .iter()
            .all(|(path, _, _)| !path.contains("shared"))
    );
    let query = &fixture.dav_calls[3].2;
    assert!(query.contains("collation=\"i;octet\" match-type=\"equals\""));
    assert!(query.contains("a&lt;&amp;&quot;&apos;uid"));
    assert!(query.contains("<C:nresults>2</C:nresults>"));
    server.abort();
}

#[tokio::test]
async fn native_export_rejects_ambiguous_and_wrong_uid_cards() {
    let data = "BEGIN:VCARD\nVERSION:4.0\nUID:uid\nEND:VCARD\n";
    let (jmap, _, server) = setup(export_fixture("uid", 2, &[data, data])).await;
    assert_eq!(
        export(&jmap, "contact").await.unwrap_err().code(),
        "contact.export_ambiguous"
    );
    server.abort();
    let mut fixture = export_fixture("uid", 1, &[data]);
    fixture.parsed = VecDeque::from([Some(card("other"))]);
    let (jmap, _, server) = setup(fixture).await;
    assert_eq!(
        export(&jmap, "contact").await.unwrap_err().code(),
        "stalwart.unavailable"
    );
    server.abort();
}

#[tokio::test]
async fn native_export_rejects_foreign_principal_and_foreign_card_href() {
    let mut fixture = export_fixture("uid", 1, &[""]);
    fixture.dav[0].3 = multistatus(&response(
        "/dav/card/",
        "<D:current-user-principal><D:href>/dav/pal/shared%40example.org/</D:href></D:current-user-principal>",
    ));
    let (jmap, fixture, server) = setup(fixture).await;
    assert_eq!(
        export(&jmap, "contact").await.unwrap_err().code(),
        "auth.forbidden"
    );
    assert_eq!(fixture.lock().unwrap().dav_calls.len(), 1);
    server.abort();
    let mut fixture = export_fixture("uid", 1, &[""]);
    fixture.dav[3].3 = multistatus(&response(
        "/dav/card/shared%40example.org/book/native.vcf",
        "<C:address-data>private</C:address-data><D:getetag>etag</D:getetag>",
    ));
    let (jmap, _, server) = setup(fixture).await;
    assert_eq!(
        export(&jmap, "contact").await.unwrap_err().code(),
        "auth.forbidden"
    );
    server.abort();
}

#[tokio::test]
async fn native_export_rejects_limits_and_safe_http_errors() {
    let (jmap, _, server) = setup(export_fixture("uid", 101, &[])).await;
    assert_eq!(
        export(&jmap, "contact").await.unwrap_err().code(),
        "contact.export_limit"
    );
    server.abort();
    for (status, code) in [
        (429, "auth.rate_limited"),
        (403, "auth.forbidden"),
        (503, "stalwart.unavailable"),
        (302, "stalwart.unavailable"),
    ] {
        let mut fixture = export_fixture("uid", 1, &[""]);
        fixture.dav[0].2 = status;
        fixture.dav[0].3 = "private native error".into();
        let (jmap, _, server) = setup(fixture).await;
        let error = export(&jmap, "contact").await.unwrap_err();
        assert_eq!(error.code(), code);
        assert!(!format!("{error:?}").contains("private"));
        server.abort();
    }
}

#[tokio::test]
async fn native_export_rejects_two_cards_in_one_book_and_oversized_vcard() {
    let mut fixture = export_fixture("uid", 1, &[""]);
    let book = format!("{HOME}book-0/");
    fixture.dav[3].3 = multistatus(
        &(response(
            &format!("{book}one.vcf"),
            "<D:getetag>one</D:getetag><C:address-data/>",
        ) + &response(
            &format!("{book}two.vcf"),
            "<D:getetag>two</D:getetag><C:address-data/>",
        )),
    );
    let (jmap, _, server) = setup(fixture).await;
    assert_eq!(
        export(&jmap, "contact").await.unwrap_err().code(),
        "contact.export_ambiguous"
    );
    server.abort();
    let data = "x".repeat(MAX_IMPORT_BYTES + 1);
    let (jmap, _, server) = setup(export_fixture("uid", 1, &[&data])).await;
    assert_eq!(
        export(&jmap, "contact").await.unwrap_err().code(),
        "contact.export_limit"
    );
    server.abort();
}

#[tokio::test]
async fn native_export_rejects_duplicate_own_home_and_malformed_propstat() {
    let mut fixture = export_fixture("uid", 1, &[""]);
    fixture.dav[1].3 = multistatus(&response(
        PRINCIPAL,
        &format!(
            "<C:addressbook-home-set><D:href>{HOME}</D:href><D:href>{HOME}</D:href></C:addressbook-home-set>"
        ),
    ));
    let (jmap, _, server) = setup(fixture).await;
    assert_eq!(
        export(&jmap, "contact").await.unwrap_err().code(),
        "auth.forbidden"
    );
    server.abort();
    let mut fixture = export_fixture("uid", 1, &[""]);
    fixture.dav[0].3 = fixture.dav[0]
        .3
        .replace("HTTP/1.1 200 OK", "HTTP/1.1 404 Not Found");
    let (jmap, _, server) = setup(fixture).await;
    assert_eq!(
        export(&jmap, "contact").await.unwrap_err().code(),
        "stalwart.unavailable"
    );
    server.abort();
}

#[tokio::test]
async fn native_import_invalid_file_uses_native_parser_and_never_creates() {
    let fixture = Fixture {
        parsed: VecDeque::from([None]),
        ..Fixture::default()
    };
    let (jmap, fixture, server) = setup(fixture).await;
    assert_eq!(
        import(&jmap, b"not a vCard".to_vec(), "book")
            .await
            .unwrap_err()
            .code(),
        "contact.import_invalid"
    );
    let fixture = fixture.lock().unwrap();
    assert_eq!(fixture.uploads, 1);
    assert!(
        fixture
            .calls
            .iter()
            .any(|call| call["methodCalls"][0][0] == "ContactCard/parse")
    );
    assert!(
        !fixture
            .calls
            .iter()
            .any(|call| call["methodCalls"][0][0] == "ContactCard/set")
    );
    server.abort();
}

#[tokio::test]
async fn native_export_rejects_changed_snapshot_before_returning_vcard() {
    use axum::response::IntoResponse;

    let data = "BEGIN:VCARD\nVERSION:4.0\nUID:uid\nFN:Example\nEND:VCARD\n";
    for change in ["state", "metadata", "uid", "deleted"] {
        let mut fixture = export_fixture("uid", 1, &[data]);
        let original = fixture.cards["contact"].clone();
        let mut changed = original.clone();
        let mut state = "snapshot";
        match change {
            "state" => state = "changed",
            "metadata" => changed["media"]["photo"]["uri"] = json!("data:image/png;base64,AQ=="),
            "uid" => changed["uid"] = json!("reassigned"),
            "deleted" => {}
            _ => unreachable!(),
        }
        let readback = if change == "deleted" {
            json!({"state":"changed","list":[],"notFound":["contact"]})
        } else {
            json!({"state":state,"list":[changed],"notFound":[]})
        };
        fixture.contact_get_responses = VecDeque::from([
            json!({"state":"snapshot","list":[original],"notFound":[]}),
            readback,
        ]);
        let (jmap, fixture, server) = setup(fixture).await;
        let error = export(&jmap, "contact")
            .await
            .expect_err("a changed snapshot must not return vCard bytes");
        assert_eq!(error.code(), "contact.export_changed");
        assert_eq!(error.into_response().status(), StatusCode::CONFLICT);
        let fixture = fixture.lock().unwrap();
        assert_eq!(
            fixture
                .calls
                .iter()
                .filter(|request| request["methodCalls"][0][0] == "ContactCard/get")
                .count(),
            2
        );
        assert!(fixture.contact_get_responses.is_empty());
        assert_eq!(fixture.dav_calls.len(), 4);
        assert_eq!(fixture.uploads, 1);
        server.abort();
    }
}

#[tokio::test]
async fn native_export_requires_nonempty_initial_snapshot_state() {
    let data = "BEGIN:VCARD\nVERSION:4.0\nUID:uid\nEND:VCARD\n";
    for state in [Value::Null, json!("")] {
        let mut fixture = export_fixture("uid", 1, &[data]);
        fixture.contact_get_responses.push_back(json!({
            "state":state,"list":[fixture.cards["contact"]],"notFound":[],
        }));
        let (jmap, fixture, server) = setup(fixture).await;
        let error = export(&jmap, "contact").await.unwrap_err();
        assert_eq!(error.code(), "stalwart.unavailable");
        assert_eq!(error.into_response().status(), StatusCode::BAD_GATEWAY);
        let fixture = fixture.lock().unwrap();
        assert_eq!(fixture.dav_calls.len(), 0);
        assert_eq!(fixture.uploads, 0);
        server.abort();
    }
}

#[tokio::test]
async fn native_export_requires_nonempty_readback_snapshot_state() {
    let data = "BEGIN:VCARD\nVERSION:4.0\nUID:uid\nEND:VCARD\n";
    for state in [Value::Null, json!("")] {
        let mut fixture = export_fixture("uid", 1, &[data]);
        let original = fixture.cards["contact"].clone();
        fixture.contact_get_responses = VecDeque::from([
            json!({"state":"snapshot","list":[original],"notFound":[]}),
            json!({"state":state,"list":[original],"notFound":[]}),
        ]);
        let (jmap, fixture, server) = setup(fixture).await;
        let error = export(&jmap, "contact").await.unwrap_err();
        assert_eq!(error.code(), "stalwart.unavailable");
        assert_eq!(error.into_response().status(), StatusCode::BAD_GATEWAY);
        assert_eq!(
            fixture
                .lock()
                .unwrap()
                .calls
                .iter()
                .filter(|request| request["methodCalls"][0][0] == "ContactCard/get")
                .count(),
            2
        );
        server.abort();
    }
}
