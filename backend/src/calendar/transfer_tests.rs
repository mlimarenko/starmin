//! Calendar transfer tests exercise the real bearer transport against a
//! loopback native boundary: import (`CalendarEvent/parse` + `set`), export
//! (`CalendarEvent/get` + `CalDAV` `REPORT`/`GET`) and the invitation guard.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::{
    Json, Router,
    routing::{any, get, post},
};
use serde_json::{Value, json};

use super::import::{MAX_IMPORT_BYTES, import, import_invitation};
use super::*;
use crate::jmap::{CORE, JmapTransport, MAIL};

#[derive(Clone)]
struct DavStep {
    path: String,
    method: String,
    depth: String,
    status: u16,
    body: String,
    content_type: &'static str,
}

#[derive(Default)]
struct Fixture {
    parsed: std::collections::VecDeque<Option<Value>>,
    identities: Vec<Value>,
    query_ids: std::collections::VecDeque<Vec<String>>,
    events: HashMap<String, Value>,
    calendars: HashMap<String, Value>,
    set_error: Option<Value>,
    calls: Vec<Value>,
    uploads: usize,
    dav: std::collections::VecDeque<DavStep>,
    dav_calls: Vec<(String, String, String, String)>,
    part_message: Option<Value>,
    part_bytes: Vec<u8>,
    wrong_account: bool,
}

type Shared = Arc<Mutex<Fixture>>;

#[tokio::test]
async fn invalid_timezone_never_reaches_native_create_update_or_query() {
    let (jmap, fixture, server) = setup(Fixture::default()).await;
    let event: EventWrite = serde_json::from_value(json!({"calendar_id":"calendar", "title":"Example", "description":"",
        "start":"2026-03-08T09:00:00", "time_zone":"Not/AZone", "all_day":false, "duration_minutes":60})).unwrap();
    let calendar = CalendarWrite {
        name: "Example".into(),
        color: "#123456".into(),
        time_zone: "Not/AZone".into(),
    };
    let window = EventWindow {
        calendar_id: "calendar".into(),
        after: "2026-03-01T00:00:00".into(),
        before: "2026-03-31T00:00:00".into(),
        time_zone: "Not/AZone".into(),
    };
    assert_eq!(
        create_calendar(&jmap, &calendar)
            .await
            .err()
            .unwrap()
            .code(),
        "calendar.invalid"
    );
    assert_eq!(
        update_calendar(&jmap, "calendar", &calendar)
            .await
            .unwrap_err()
            .code(),
        "calendar.invalid"
    );
    assert_eq!(
        create_event(&jmap, &event).await.err().unwrap().code(),
        "calendar.invalid"
    );
    assert_eq!(
        update_event(&jmap, "event", &event)
            .await
            .unwrap_err()
            .code(),
        "calendar.invalid"
    );
    assert_eq!(
        events(&jmap, &window).await.unwrap_err().code(),
        "calendar.invalid"
    );
    assert_eq!(fixture.lock().unwrap().calls.len(), 0);
    server.abort();
}

fn bearer(headers: &HeaderMap) {
    let authorization = headers.get("authorization").unwrap().to_str().unwrap();
    assert!(authorization.starts_with("Bearer "));
    assert!(headers.get("cookie").is_none());
}

async fn session(headers: HeaderMap) -> Json<Value> {
    bearer(&headers);
    Json(json!({
        "username":"person@example.com", "capabilities":{CORE:{},MAIL:{},CALENDARS:{}},
        "primaryAccounts":{MAIL:"mail",CALENDARS:"calendars"},
        "accounts":{"mail":{"isPersonal":true,"accountCapabilities":{MAIL:{}}},
            "calendars":{"isPersonal":true,"accountCapabilities":{CALENDARS:{}}},
            "shared":{"isPersonal":false,"accountCapabilities":{CALENDARS:{}}}},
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
    assert_eq!(headers["content-type"], "text/calendar");
    assert!(bytes.len() <= MAX_IMPORT_BYTES);
    let mut fixture = shared.lock().unwrap();
    fixture.uploads += 1;
    let blob = format!("blob{}", fixture.uploads);
    fixture.part_bytes = bytes.to_vec();
    Json(json!({"accountId":"calendars","blobId":blob}))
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
    let account = if method == "Email/get" {
        "mail"
    } else {
        "calendars"
    };
    assert_eq!(args["accountId"], account);
    let mut result = match method {
        "Email/get" => match &fixture.part_message {
            Some(message) => json!({"list":[message],"notFound":[],"state":"mail-state"}),
            None => json!({"list":[],"notFound":[args["ids"][0]],"state":"mail-state"}),
        },
        "Calendar/get" => {
            let id = args["ids"][0].as_str().unwrap();
            match fixture.calendars.get(id) {
                Some(calendar) => json!({"list":[calendar],"notFound":[],"state":"cal-state"}),
                None => json!({"list":[],"notFound":[id]}),
            }
        }
        "CalendarEvent/get" => {
            let id = args["ids"][0].as_str().unwrap();
            match fixture.events.get(id) {
                Some(event) => json!({"list":[event],"notFound":[],"state":"event-state"}),
                None => json!({"list":[],"notFound":[id],"state":"event-state"}),
            }
        }
        "CalendarEvent/query" => {
            let ids = fixture.query_ids.pop_front().unwrap_or_default();
            json!({"ids":ids,"queryState":"q"})
        }
        "CalendarEvent/parse" => {
            let blob = args["blobIds"][0].as_str().unwrap();
            match fixture.parsed.pop_front().expect("expected native parse") {
                Some(event) => json!({"parsed":{blob:[event]},"notParsable":[],"notFound":[]}),
                None => json!({"parsed":{},"notParsable":[blob],"notFound":[]}),
            }
        }
        "CalendarEvent/set" => {
            assert_eq!(
                args["sendSchedulingMessages"], false,
                "import must never send scheduling mail"
            );
            let key = args["create"]
                .as_object()
                .unwrap()
                .keys()
                .next()
                .unwrap()
                .clone();
            if let Some(error) = fixture.set_error.clone() {
                json!({"created":{},"notCreated":{key:error}})
            } else {
                json!({"created":{key:{"id":"created-event"}},"notCreated":{}})
            }
        }
        "ParticipantIdentity/get" => json!({"list":fixture.identities,"notFound":[]}),
        _ => panic!("unexpected native method {method}"),
    };
    if fixture.wrong_account {
        result["accountId"] = json!("shared");
    } else {
        result["accountId"] = json!(account);
    }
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
    let depth = headers
        .get("depth")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = axum::body::to_bytes(request.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    let mut fixture = shared.lock().unwrap();
    fixture
        .dav_calls
        .push((path.clone(), method.clone(), depth.clone(), body));
    let step = fixture.dav.pop_front().expect("unexpected DAV request");
    assert_eq!(path, step.path);
    assert_eq!(method, step.method);
    if !step.depth.is_empty() {
        assert_eq!(depth, step.depth);
    }
    (
        StatusCode::from_u16(step.status).unwrap(),
        [("content-type", step.content_type)],
        step.body,
    )
        .into_response()
}

async fn setup(fixture: Fixture) -> (UserJmap, Shared, tokio::task::JoinHandle<()>) {
    let fixture = Arc::new(Mutex::new(fixture));
    let router = Router::new()
        .route("/jmap/session", get(session))
        .route("/jmap/", post(call))
        .route("/upload/mail/", post(upload))
        .route("/upload/calendars/", post(upload))
        .route("/blob/mail/{blob}/{name}", get(blob))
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

async fn blob(State(shared): State<Shared>, headers: HeaderMap) -> impl IntoResponse {
    bearer(&headers);
    (
        [("content-type", "text/calendar")],
        shared.lock().unwrap().part_bytes.clone(),
    )
}

fn calendar(id: &str) -> Value {
    json!({"id":id,"name":"Personal","isDefault":true,
        "myRights":{"mayReadItems":true,"mayWriteAll":true,"mayWriteOwn":true,"mayRSVP":true,"mayDelete":true}})
}

fn event_json(uid: &str) -> Value {
    json!({"@type":"Event","uid":uid,"title":"Meeting","start":"2026-03-08T09:00:00",
        "timeZone":"America/New_York","duration":"PT1H","showWithoutTime":false})
}

const REQUEST: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:u\r\nDTSTART:20260308T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

fn base_fixture(uid: &str) -> Fixture {
    let mut events = HashMap::new();
    events.insert("event".into(), {
        let mut event = event_json(uid);
        event["id"] = json!("event");
        event["calendarIds"] = json!({"cal":true});
        event
    });
    Fixture {
        events,
        calendars: HashMap::from([("cal".into(), calendar("cal"))]),
        ..Fixture::default()
    }
}

#[tokio::test]
async fn import_creates_one_event_without_scheduling() {
    let fixture = Fixture {
        parsed: std::collections::VecDeque::from([Some(event_json("u"))]),
        query_ids: std::collections::VecDeque::from([vec![]]),
        calendars: HashMap::from([("cal".into(), calendar("cal"))]),
        ..Fixture::default()
    };
    let (jmap, fixture, server) = setup(fixture).await;
    let result = import(&jmap, REQUEST.as_bytes().to_vec(), "cal", true)
        .await
        .unwrap();
    assert_eq!(result.outcome, super::import::ImportOutcome::Created);
    assert_eq!(result.id, "created-event");
    assert_eq!(result.uid, "u");
    let fixture = fixture.lock().unwrap();
    let sets: Vec<_> = fixture
        .calls
        .iter()
        .filter(|c| c["methodCalls"][0][0] == "CalendarEvent/set")
        .collect();
    assert_eq!(sets.len(), 1);
    assert_eq!(
        sets[0]["methodCalls"][0][1]["sendSchedulingMessages"],
        false
    );
    assert_eq!(
        sets[0]["methodCalls"][0][1]["create"]["resource"]["calendarIds"],
        json!({"cal":true})
    );
    server.abort();
}

#[tokio::test]
async fn import_detects_existing_uid_without_a_second_write() {
    let fixture = Fixture {
        parsed: std::collections::VecDeque::from([Some(event_json("u"))]),
        query_ids: std::collections::VecDeque::from([vec!["event".into()]]),
        calendars: HashMap::from([("cal".into(), calendar("cal"))]),
        ..Fixture::default()
    };
    let (jmap, fixture, server) = setup(fixture).await;
    let result = import(&jmap, REQUEST.as_bytes().to_vec(), "cal", true)
        .await
        .unwrap();
    assert_eq!(
        result.outcome,
        super::import::ImportOutcome::AlreadyImported
    );
    assert_eq!(result.id, "event");
    assert!(
        !fixture
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|c| c["methodCalls"][0][0] == "CalendarEvent/set")
    );
    server.abort();
}

#[tokio::test]
async fn import_guards_run_before_any_native_call() {
    let (jmap, fixture, server) = setup(base_fixture("u")).await;
    assert_eq!(
        import(&jmap, REQUEST.as_bytes().to_vec(), "cal", false)
            .await
            .unwrap_err()
            .code(),
        "calendar.import_unconfirmed"
    );
    assert_eq!(
        import(&jmap, Vec::new(), "cal", true)
            .await
            .unwrap_err()
            .code(),
        "calendar.import_empty"
    );
    assert_eq!(
        import(&jmap, vec![b'x'; MAX_IMPORT_BYTES + 1], "cal", true)
            .await
            .unwrap_err()
            .code(),
        "calendar.import_too_large"
    );
    for bad in [
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:u\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:b\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        "not an event",
    ] {
        let code = import(&jmap, bad.as_bytes().to_vec(), "cal", true)
            .await
            .unwrap_err()
            .code();
        assert!(
            matches!(
                code,
                "calendar.import_unsupported_method" | "calendar.import_invalid"
            ),
            "{code}"
        );
    }
    for id in [
        String::new(),
        "x".repeat(super::import::MAX_IMPORT_CALENDAR_ID_BYTES + 1),
    ] {
        assert_eq!(
            import(&jmap, REQUEST.as_bytes().to_vec(), &id, true)
                .await
                .unwrap_err()
                .code(),
            "calendar.invalid"
        );
    }
    let fixture = fixture.lock().unwrap();
    assert_eq!(fixture.calls.len(), 0);
    assert_eq!(fixture.uploads, 0);
    drop(fixture);
    server.abort();
}

#[tokio::test]
async fn import_rejects_unreadable_destination_and_native_set_failure() {
    let mut fixture = base_fixture("u");
    let mut locked = calendar("cal");
    locked["myRights"]["mayWriteAll"] = json!(false);
    locked["myRights"]["mayWriteOwn"] = json!(false);
    fixture.calendars.insert("cal".into(), locked);
    let (jmap, _, server) = setup(fixture).await;
    assert_eq!(
        import(&jmap, REQUEST.as_bytes().to_vec(), "cal", true)
            .await
            .unwrap_err()
            .code(),
        "auth.forbidden"
    );
    server.abort();

    let fixture = Fixture {
        parsed: std::collections::VecDeque::from([Some(event_json("u"))]),
        query_ids: std::collections::VecDeque::from([vec![]]),
        calendars: HashMap::from([("cal".into(), calendar("cal"))]),
        set_error: Some(json!({"type":"invalidProperties"})),
        ..Fixture::default()
    };
    let (jmap, _, server) = setup(fixture).await;
    assert_eq!(
        import(&jmap, REQUEST.as_bytes().to_vec(), "cal", true)
            .await
            .unwrap_err()
            .code(),
        "calendar.invalid"
    );
    server.abort();
}

const CALHOME: &str = "/dav/cal/person%40example.com/";
const CALPRINCIPAL: &str = "/dav/pal/person%40example.com/";

fn multistatus(items: &str) -> String {
    format!(
        "<D:multistatus xmlns:D=\"DAV:\" xmlns:A=\"urn:ietf:params:xml:ns:caldav\">{items}</D:multistatus>"
    )
}

fn response(href: &str, properties: &str) -> String {
    format!(
        "<D:response><D:href>{href}</D:href><D:propstat><D:prop>{properties}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
    )
}

/// Build an export fixture whose DAV queue is discovery (3 steps), one REPORT,
/// one GET, and one native parse verification.
fn export_fixture(uid: &str, calendar_count: usize, calendars_with_uid: &[usize]) -> Fixture {
    let mut fixture = base_fixture(uid);
    fixture.dav.push_back(DavStep {
        path: "/dav/cal/".into(),
        method: "PROPFIND".into(),
        depth: "0".into(),
        status: 207,
        body: multistatus(&response(
            "/dav/cal/",
            &format!("<D:current-user-principal><D:href>{CALPRINCIPAL}</D:href></D:current-user-principal>"),
        )),
        content_type: "application/xml",
    });
    fixture.dav.push_back(DavStep {
        path: CALPRINCIPAL.into(),
        method: "PROPFIND".into(),
        depth: "0".into(),
        status: 207,
        body: multistatus(&response(
            CALPRINCIPAL,
            &format!("<A:calendar-home-set><D:href>{CALHOME}</D:href><D:href>/dav/cal/shared%40example.org/</D:href></A:calendar-home-set>"),
        )),
        content_type: "application/xml",
    });
    let mut listing = response(CALHOME, "<D:resourcetype><D:collection/></D:resourcetype>");
    for index in 0..calendar_count {
        let href = format!("{CALHOME}cal-{index}/");
        listing.push_str(&response(
            &href,
            "<D:resourcetype><D:collection/><A:calendar/></D:resourcetype>",
        ));
        if calendars_with_uid.contains(&index) {
            fixture.dav.push_back(DavStep {
                path: href.clone(),
                method: "REPORT".into(),
                depth: "1".into(),
                status: 207,
                body: multistatus(&response(
                    &format!("{href}native.ics"),
                    "<D:getetag>etag</D:getetag>",
                )),
                content_type: "application/xml",
            });
            fixture.dav.push_back(DavStep {
                path: format!("{href}native.ics"),
                method: "GET".into(),
                depth: String::new(),
                status: 200,
                body: REQUEST.into(),
                content_type: "text/calendar; charset=utf-8",
            });
            fixture.parsed.push_back(Some(event_json(uid)));
        } else {
            fixture.dav.push_back(DavStep {
                path: href,
                method: "REPORT".into(),
                depth: "1".into(),
                status: 207,
                body: multistatus(""),
                content_type: "application/xml",
            });
        }
    }
    fixture.dav.insert(
        2,
        DavStep {
            path: CALHOME.into(),
            method: "PROPFIND".into(),
            depth: "1".into(),
            status: 207,
            body: multistatus(&listing),
            content_type: "application/xml",
        },
    );
    fixture
}

#[tokio::test]
async fn export_returns_raw_native_icalendar_and_rejects_missing_uid() {
    let (jmap, _, server) = setup(export_fixture("u", 2, &[1])).await;
    assert_eq!(
        super::dav::export(&jmap, "event").await.unwrap(),
        REQUEST.as_bytes()
    );
    server.abort();

    let mut fixture = export_fixture("u", 1, &[]);
    fixture
        .events
        .get_mut("event")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("uid");
    let (jmap, fixture, server) = setup(fixture).await;
    let error = super::dav::export(&jmap, "event").await.unwrap_err();
    assert_eq!(error.code(), "calendar.export_uid_missing");
    assert_eq!(error.into_response().status(), StatusCode::CONFLICT);
    assert_eq!(fixture.lock().unwrap().dav_calls.len(), 0);
    server.abort();
}

#[tokio::test]
async fn export_confines_discovery_and_rejects_foreign_href() {
    // A foreign principal is refused after the first PROPFIND.
    let mut fixture = export_fixture("u", 1, &[]);
    fixture.dav[0].body = multistatus(&response(
        "/dav/cal/",
        "<D:current-user-principal><D:href>/dav/pal/shared%40example.org/</D:href></D:current-user-principal>",
    ));
    let (jmap, fixture, server) = setup(fixture).await;
    assert_eq!(
        super::dav::export(&jmap, "event").await.unwrap_err().code(),
        "auth.forbidden"
    );
    assert_eq!(fixture.lock().unwrap().dav_calls.len(), 1);
    server.abort();

    // A REPORT cannot smuggle a href outside the confined collection.
    let mut fixture = export_fixture("u", 1, &[0]);
    let report = fixture
        .dav
        .iter_mut()
        .find(|step| step.method == "REPORT")
        .unwrap();
    report.body = multistatus(&response(
        "/dav/cal/shared%40example.org/cal/native.ics",
        "<D:getetag>etag</D:getetag>",
    ));
    let (jmap, _, server) = setup(fixture).await;
    assert_eq!(
        super::dav::export(&jmap, "event").await.unwrap_err().code(),
        "auth.forbidden"
    );
    server.abort();
}

#[tokio::test]
async fn export_reports_own_home_scope_instead_of_misleading_not_found() {
    let (jmap, fixture, server) = setup(export_fixture("u", 1, &[])).await;
    assert_eq!(
        super::dav::export(&jmap, "event").await.unwrap_err().code(),
        "calendar.export_scope"
    );
    assert!(
        fixture
            .lock()
            .unwrap()
            .dav_calls
            .iter()
            .all(|call| !call.0.contains("shared"))
    );
    server.abort();
}

#[tokio::test]
async fn file_import_accepts_a_utf8_byte_order_mark() {
    let mut fixture = base_fixture("u");
    fixture.parsed.push_back(Some(event_json("u")));
    let (jmap, _, server) = setup(fixture).await;
    let bytes = format!("\u{feff}{REQUEST}").into_bytes();
    assert_eq!(
        import(&jmap, bytes, "cal", true).await.unwrap().outcome,
        super::import::ImportOutcome::Created
    );
    server.abort();
}

#[tokio::test]
async fn invitation_body_bound_does_not_trust_advertised_part_size() {
    let mut fixture = base_fixture("u");
    fixture.part_message = Some(json!({"id":"msg","bodyStructure":{
        "blobId":"p","partId":"2","type":"text/calendar","size":1,"name":"invite.ics"}}));
    fixture.part_bytes = vec![b'x'; MAX_IMPORT_BYTES + 1];
    let (jmap, fixture, server) = setup(fixture).await;
    assert_eq!(
        import_invitation(&jmap, "msg", "p", "cal", true)
            .await
            .unwrap_err()
            .code(),
        "stalwart.unavailable"
    );
    assert!(
        !fixture
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|call| call["methodCalls"][0][0] == "CalendarEvent/parse")
    );
    server.abort();
}

#[tokio::test]
async fn export_rejects_limits_and_safe_http_errors() {
    let (jmap, _, server) = setup(export_fixture("u", 101, &[])).await;
    assert_eq!(
        super::dav::export(&jmap, "event").await.unwrap_err().code(),
        "calendar.export_limit"
    );
    server.abort();

    for (status, code) in [
        (429, "auth.rate_limited"),
        (403, "auth.forbidden"),
        (503, "stalwart.unavailable"),
        (302, "stalwart.unavailable"),
    ] {
        let mut fixture = export_fixture("u", 1, &[]);
        fixture.dav[0].status = status;
        fixture.dav[0].body = "private native error".into();
        let (jmap, _, server) = setup(fixture).await;
        let error = super::dav::export(&jmap, "event").await.unwrap_err();
        assert_eq!(error.code(), code);
        assert!(!format!("{error:?}").contains("private"));
        server.abort();
    }
}

#[tokio::test]
async fn invitation_requires_owned_request_part_and_recipient() {
    // A non-calendar part is refused before any parse.
    let mut fixture = base_fixture("u");
    fixture.part_message = Some(json!({"id":"msg","bodyStructure":{
        "blobId":"p","partId":"2","type":"text/plain","size":1}}));
    let (jmap, fixture, server) = setup(fixture).await;
    assert_eq!(
        import_invitation(&jmap, "msg", "p", "cal", true)
            .await
            .unwrap_err()
            .code(),
        "calendar.invitation_part"
    );
    assert!(
        !fixture
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|c| c["methodCalls"][0][0] == "CalendarEvent/parse")
    );
    server.abort();

    // METHOD:REPLY is not a fresh event.
    let mut fixture = base_fixture("u");
    fixture.part_message = Some(json!({"id":"msg","bodyStructure":{
        "blobId":"p","partId":"2","type":"text/calendar","size":1,"name":"invite.ics"}}));
    let (jmap, fixture, server) = setup(fixture).await;
    let reply = REQUEST.replace("BEGIN:VEVENT", "METHOD:REPLY\r\nBEGIN:VEVENT");
    // Simulate the owned message body by overriding the download response.
    fixture.lock().unwrap().part_bytes = reply.into_bytes();
    assert_eq!(
        import_invitation(&jmap, "msg", "p", "cal", true)
            .await
            .unwrap_err()
            .code(),
        "calendar.import_unsupported_method"
    );
    server.abort();

    // A REQUEST whose parsed participants do not include the caller is refused.
    let mut fixture = base_fixture("u");
    fixture.part_message = Some(json!({"id":"msg","bodyStructure":{
        "blobId":"p","partId":"2","type":"text/calendar","size":1,"name":"invite.ics"}}));
    fixture.identities = vec![json!({"id":"i","calendarAddress":"mailto:person@example.com"})];
    fixture.parsed = std::collections::VecDeque::from([Some(event_json("u"))]);
    fixture.part_bytes = REQUEST
        .replace("BEGIN:VEVENT", "METHOD:REQUEST\r\nBEGIN:VEVENT")
        .into_bytes();
    let (jmap, _, server) = setup(fixture).await;
    assert_eq!(
        import_invitation(&jmap, "msg", "p", "cal", true)
            .await
            .unwrap_err()
            .code(),
        "calendar.invitation_not_recipient"
    );
    server.abort();
}

#[tokio::test]
async fn incoming_request_is_imported_once_without_sending_mail() {
    let mut fixture = base_fixture("u");
    fixture.part_message = Some(json!({"id":"msg","bodyStructure":{
        "blobId":"p","partId":"2","type":"text/calendar","size":1,"name":"invite.ics"}}));
    fixture.part_bytes = REQUEST
        .replace("BEGIN:VEVENT", "METHOD:REQUEST\r\nBEGIN:VEVENT")
        .into_bytes();
    fixture.identities = vec![json!({"id":"i","calendarAddress":"mailto:person@example.com"})];
    let mut parsed = event_json("u");
    parsed["participants"] = json!({
        "organizer":{"calendarAddress":"mailto:organizer@example.org","roles":{"owner":true}},
        "attendee":{"calendarAddress":"mailto:person@example.com","roles":{"attendee":true}}
    });
    fixture.parsed.push_back(Some(parsed));
    let (jmap, fixture, server) = setup(fixture).await;
    let outcome = import_invitation(&jmap, "msg", "p", "cal", true)
        .await
        .unwrap();
    assert_eq!(outcome.outcome, super::import::ImportOutcome::Created);
    assert_eq!(
        fixture
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|call| call["methodCalls"][0][0] == "CalendarEvent/set")
            .count(),
        1
    );
    server.abort();
}
