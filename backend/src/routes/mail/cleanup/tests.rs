use super::*;
use crate::auth::{Delegation, Role};

fn operator(role: Role) -> Operator {
    Operator {
        user_id: 1,
        login: "fixture".into(),
        name: "Fixture".into(),
        role,
        delegation: None,
        csrf_token: String::new(),
        ip: None,
    }
}

fn row(id: &str, folders: &[&str]) -> Metadata {
    Metadata {
        id: id.into(),
        size: 1024,
        received_at: "2020-01-01T00:00:00Z".parse().unwrap(),
        mailbox_ids: folders.iter().map(|id| ((*id).into(), true)).collect(),
        keywords: BTreeMap::new(),
    }
}

fn older(folder: &str) -> CleanupSelection {
    older_folders(&[folder])
}

fn older_folders(folders: &[&str]) -> CleanupSelection {
    CleanupSelection::Older {
        folder_ids: folders.iter().map(|folder| (*folder).into()).collect(),
        before: "2021-01-01T00:00:00Z".parse().unwrap(),
    }
}

#[test]
fn older_requires_a_nonempty_unique_bounded_explicit_scope() {
    for folders in [
        vec![],
        vec!["inbox", "inbox"],
        vec![""],
        vec!["bad id"],
        vec!["inbox", ""],
    ] {
        assert!(
            older_folders(&folders)
                .authorize(&operator(Role::Operator))
                .is_err()
        );
    }
    let folders: Vec<_> = (0..=MAX_FOLDERS).map(|id| id.to_string()).collect();
    let mut selection = CleanupSelection::Older {
        folder_ids: folders,
        before: "2021-01-01T00:00:00Z".parse().unwrap(),
    };
    assert!(selection.authorize(&operator(Role::Operator)).is_err());
    let CleanupSelection::Older { folder_ids, .. } = &mut selection else {
        unreachable!()
    };
    folder_ids.pop();
    assert!(selection.authorize(&operator(Role::Operator)).is_ok());
    assert!(
        older(&"x".repeat(257))
            .authorize(&operator(Role::Operator))
            .is_err()
    );
    for request in [
        json!({"kind":"older","folder_id":"inbox","before":"2021-01-01T00:00:00Z"}),
        json!({"kind":"older","folder_ids":["inbox"],"folder_id":"inbox","before":"2021-01-01T00:00:00Z"}),
        json!({"kind":"older","folder_ids":["inbox"],"before":"invalid"}),
    ] {
        assert!(serde_json::from_value::<CleanupSelection>(request).is_err());
    }
}

#[test]
fn explicit_sources_reject_missing_and_protected_folders_without_expansion() {
    let folders = vec![
        json!({"id":"inbox","role":"inbox"}),
        json!({"id":"archive","role":null}),
        json!({"id":"sent","role":"sent"}),
        json!({"id":"drafts","role":"drafts"}),
        json!({"id":"trash","role":"trash"}),
        json!({"id":"later","role":null}),
    ];
    let selection = older_folders(&["archive", "inbox"]);
    assert_eq!(selection.sources(), ["archive", "inbox"]);
    assert!(validate_sources(&selection, &selection.sources(), "trash", &folders).is_ok());
    for excluded in ["missing", "sent", "drafts", "trash"] {
        let selection = older_folders(&["inbox", excluded]);
        assert!(validate_sources(&selection, &selection.sources(), "trash", &folders).is_err());
    }
    let selection = CleanupSelection::Selected {
        folder_id: "sent".into(),
        ids: vec!["one".into()],
    };
    assert_eq!(selection.sources(), ["sent"]);
    assert!(validate_sources(&selection, &selection.sources(), "trash", &folders).is_ok());
    assert_eq!(CleanupSelection::Trash {}.sources().len(), 0);
}

#[test]
fn multi_folder_query_is_one_global_union_with_date_and_draft_guards() {
    let selection = older_folders(&["archive", "inbox"]);
    assert_eq!(
        filter(&selection, "trash"),
        json!({"operator":"AND","conditions":[
            {"operator":"OR","conditions":[{"inMailbox":"archive"},{"inMailbox":"inbox"}]},
            {"before":"2021-01-01T00:00:00Z"},
            {"operator":"NOT","conditions":[{"hasKeyword":"$draft"}]}
        ]})
    );
    let (ids, total) = query_ids(&json!({"ids":["one"],"total":1})).unwrap();
    assert_eq!(ids, ["one"]);
    assert_eq!(total, 1);
    assert!(eligible(&selection, "trash", &row("one", &["archive", "inbox"])).unwrap());
    let preview = build_preview(
        selection,
        "fingerprint".into(),
        &[row("one", &["archive", "inbox"])],
        total,
        ids.len(),
        0,
    );
    assert_eq!(preview.count, 1);
    assert_eq!(preview.bytes, 1024);
    assert!(!preview.has_more);
    let preview = build_preview(older("inbox"), "fingerprint".into(), &[], 1001, LIMIT, 0);
    assert!(preview.has_more);
    assert_eq!(preview.limit, 1000);
    for response in [
        json!({"ids":["one","one"],"total":2}),
        json!({"ids":["one"],"total":0}),
        json!({"ids":[""],"total":1}),
        json!({"ids":["one"]}),
        json!({"ids":(0..=LIMIT).map(|id| id.to_string()).collect::<Vec<_>>(),"total":LIMIT+1}),
    ] {
        assert!(query_ids(&response).is_err());
    }
}

#[test]
fn explicit_selection_preview_reports_its_full_size_not_the_query_limit() {
    let rows: Vec<_> = (0..1091)
        .map(|id| row(&id.to_string(), &["inbox"]))
        .collect();
    let selection = CleanupSelection::Selected {
        folder_id: "inbox".into(),
        ids: rows.iter().map(|row| row.id.clone()).collect(),
    };
    let preview = build_preview(selection, "fingerprint".into(), &rows, 1091, rows.len(), 0);
    assert_eq!(preview.count, 1091);
    assert_eq!(preview.limit, 1091);
    assert!(!preview.has_more);
}

#[test]
fn multi_folder_move_removes_only_present_selected_memberships_once_per_message() {
    let sources = older_folders(&["archive", "inbox"]).sources();
    let request = set_args(
        "account",
        &sources,
        "trash",
        &[
            row("one", &["archive", "inbox", "sent", "other"]),
            row("two", &["inbox"]),
        ],
        "reviewed-state",
    );
    assert_eq!(
        request,
        json!({"accountId":"account","ifInState":"reviewed-state","update":{
            "one":{"mailboxIds":{"trash":true,"sent":true,"other":true}},
            "two":{"mailboxIds":{"trash":true}}
        }})
    );
    assert_eq!(request["update"].as_object().unwrap().len(), 2);
}

#[test]
fn fingerprint_refuses_changed_scope_states_memberships_and_replay() {
    let op = operator(Role::Operator);
    let selection = older_folders(&["archive", "inbox"]);
    let rows = vec![row("one", &["archive", "inbox", "other"])];
    let fingerprint = |selection: &CleanupSelection, states: (&str, &str), rows: &[Metadata]| {
        review_fingerprint("mailbox", &op, "account", states, "trash", selection, rows).unwrap()
    };
    let reviewed = fingerprint(&selection, ("folders", "emails"), &rows);
    assert!(
        confirm_fingerprint(
            &reviewed,
            &fingerprint(&selection, ("folders", "emails"), &rows)
        )
        .is_ok()
    );
    for selection in [
        older("inbox"),
        older_folders(&["archive", "inbox", "later"]),
        older_folders(&["inbox", "archive"]),
    ] {
        assert!(
            confirm_fingerprint(
                &reviewed,
                &fingerprint(&selection, ("folders", "emails"), &rows)
            )
            .is_err()
        );
    }
    for states in [("changed-folders", "emails"), ("folders", "changed-emails")] {
        assert!(confirm_fingerprint(&reviewed, &fingerprint(&selection, states, &rows)).is_err());
    }
    let changed_rows = vec![row("one", &["archive", "inbox", "other", "later"])];
    assert!(
        confirm_fingerprint(
            &reviewed,
            &fingerprint(&selection, ("folders", "emails"), &changed_rows)
        )
        .is_err()
    );
    // After a successful move, the same reviewed token cannot authorize another mutation.
    assert!(
        confirm_fingerprint(
            &reviewed,
            &fingerprint(&selection, ("folders", "after-move"), &[])
        )
        .is_err()
    );
}

#[test]
fn cleanup_is_separate_from_reading_and_directory_management() {
    for role in Role::all() {
        assert_eq!(
            older("inbox").authorize(&operator(role)).is_ok(),
            matches!(role, Role::Admin | Role::Operator)
        );
        let selection = CleanupSelection::Selected {
            folder_id: "inbox".into(),
            ids: vec!["one".into()],
        };
        assert_eq!(
            selection.authorize(&operator(role)).is_ok(),
            role == Role::Admin
        );
    }
    let mut op = operator(Role::Admin);
    op.delegation = Some(Delegation {
        token_id: 1,
        capabilities: vec![Capability::ManageDirectory, Capability::ReadMail],
    });
    assert!(older("inbox").authorize(&op).is_err());
    op.delegation = Some(Delegation {
        token_id: 1,
        capabilities: vec![Capability::ManageMail],
    });
    assert!(older("inbox").authorize(&op).is_ok());
    assert!(!op.can(Capability::ReadMail));
}

#[test]
fn selection_is_explicit_bounded_and_cannot_turn_into_full_wipe() {
    for ids in [
        Vec::new(),
        vec!["one".to_owned(), "one".to_owned()],
        vec![String::new()],
    ] {
        let selection = CleanupSelection::Selected {
            folder_id: "inbox".into(),
            ids,
        };
        assert!(selection.authorize(&operator(Role::Admin)).is_err());
    }
    // The old 1000-row whole-selection cap is gone: a longer explicit list is accepted
    // and applied in upstream-native batches. Scope stays explicit via folder_id + ids.
    let long: Vec<String> = (0..1091).map(|id| id.to_string()).collect();
    assert!(
        CleanupSelection::Selected {
            folder_id: "inbox".into(),
            ids: long,
        }
        .authorize(&operator(Role::Admin))
        .is_ok()
    );
    assert!(
        serde_json::from_value::<CleanupSelection>(json!({"kind":"trash","ids":["other"]}))
            .is_err()
    );
    assert!(serde_json::from_value::<CleanupSelection>(json!({"kind":"all"})).is_err());
    assert!(
        CleanupSelection::Older {
            folder_ids: vec!["inbox".into()],
            before: Utc::now() + chrono::Duration::days(1)
        }
        .authorize(&operator(Role::Admin))
        .is_err()
    );
}

#[test]
fn old_mail_filter_scopes_folder_date_and_excludes_drafts() {
    assert_eq!(
        filter(&older("inbox"), "trash"),
        json!({"operator":"AND","conditions":[
            {"operator":"OR","conditions":[{"inMailbox":"inbox"}]},
            {"before":"2021-01-01T00:00:00Z"},
            {"operator":"NOT","conditions":[{"hasKeyword":"$draft"}]}
        ]})
    );
    assert_eq!(
        filter(&CleanupSelection::Trash {}, "native-trash"),
        json!({"operator":"AND","conditions":[{"inMailbox":"native-trash"},
            {"operator":"NOT","conditions":[{"inMailboxOtherThan":["native-trash"]}]}]})
    );
}

#[test]
fn stale_membership_date_and_draft_changes_fail_closed() {
    assert!(eligible(&older("inbox"), "trash", &row("one", &["other"])).is_err());
    let mut boundary = row("one", &["inbox"]);
    boundary.received_at = "2021-01-01T00:00:00Z".parse().unwrap();
    assert!(eligible(&older("inbox"), "trash", &boundary).is_err());
    let mut draft = row("one", &["inbox"]);
    draft.keywords.insert("$draft".into(), true);
    assert!(eligible(&older("inbox"), "trash", &draft).is_err());
    let selected = CleanupSelection::Selected {
        folder_id: "inbox".into(),
        ids: vec!["one".into()],
    };
    assert!(eligible(&selected, "trash", &row("one", &["other"])).is_err());
}

#[test]
fn purge_never_destroys_a_copy_kept_in_another_folder() {
    assert!(
        eligible(
            &CleanupSelection::Trash {},
            "trash",
            &row("one", &["trash"])
        )
        .unwrap()
    );
    for other in ["inbox", "sent", "drafts", "archive"] {
        assert!(
            !eligible(
                &CleanupSelection::Trash {},
                "trash",
                &row("one", &["trash", other])
            )
            .unwrap()
        );
    }
    assert!(
        eligible(
            &CleanupSelection::Trash {},
            "trash",
            &row("one", &["inbox"])
        )
        .is_err()
    );
}

#[test]
fn move_preserves_other_memberships_keywords_and_message_content() {
    let mut message = row("one", &["inbox", "sent", "archive"]);
    message.keywords.insert("$seen".into(), true);
    let request = set_args(
        "account",
        &["inbox".into()],
        "native-trash",
        &[message],
        "reviewed-state",
    );
    assert_eq!(
        request,
        json!({"accountId":"account","ifInState":"reviewed-state","update":{
            "one":{"mailboxIds":{"native-trash":true,"sent":true,"archive":true}}
        }})
    );
    assert!(request.get("destroy").is_none());
    assert!(!request.to_string().contains("keywords"));
    assert!(!request.to_string().contains("blobId"));
}

#[test]
fn purge_is_exact_and_optimistically_guarded() {
    assert_eq!(
        set_args("account", &[], "trash", &[row("one", &["trash"])], "state"),
        json!({"accountId":"account","ifInState":"state","destroy":["one"]})
    );
}

#[test]
fn partial_and_unknown_results_are_not_reported_as_success() {
    let mut result = CleanupResult {
        action: CleanupAction::DeletePermanently,
        succeeded_ids: vec![],
        failed: vec![],
        not_attempted_ids: vec![],
    };
    let rows = [
        row("one", &["trash"]),
        row("two", &["trash"]),
        row("three", &["trash"]),
    ];
    let state = batch_result(
        &rows,
        &json!({"destroyed":["one"],"notDestroyed":{"two":{"type":"forbidden"}},"newState":"next"}),
        false,
        &mut result,
    )
    .unwrap();
    assert_eq!(state, "next");
    assert_eq!(result.succeeded_ids, ["one"]);
    assert_eq!(result.failed[0].id, "two");
    assert_eq!(result.failed[0].code, "mail.cleanup_failed");
    assert_eq!(result.failed[1].id, "three");
    assert_eq!(result.failed[1].code, "mail.cleanup_unknown");
    assert_eq!(result.failed.len() + result.succeeded_ids.len(), rows.len());
}

#[test]
fn malformed_native_state_never_becomes_an_empty_successful_snapshot() {
    for value in [
        Value::Null,
        json!({}),
        json!({"state":""}),
        json!({"state":12}),
    ] {
        assert!(native_string(&value, "state").is_err());
    }
}

#[test]
fn a_set_state_does_not_authorize_changes_to_the_next_batch() {
    let reviewed = [row("one", &["trash"])];
    assert!(reviewed_batch(&reviewed, "newState", &reviewed, "newState").is_ok());
    let restored = [row("one", &["inbox"])];
    assert!(reviewed_batch(&reviewed, "newState", &restored, "newState").is_err());
    let copied = [row("one", &["trash", "archive"])];
    assert!(reviewed_batch(&reviewed, "newState", &copied, "newState").is_err());
    let mut flagged = reviewed.clone();
    flagged[0].keywords.insert("$flagged".into(), true);
    assert!(reviewed_batch(&reviewed, "newState", &flagged, "newState").is_err());
    assert!(reviewed_batch(&reviewed, "newState", &reviewed, "later").is_err());
}
