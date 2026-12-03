// Included in the owning routes' tests so the existing scratch-database fixture is reused.

#[tokio::test]
async fn singleton_readback_mismatch_is_audited_as_error() {
    let (db, admin, schema) = rule_patch_database().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut original = body().to_native_update();
    original["id"] = json!("singleton");
    let fixture = axum::Router::new().route(
        "/jmap/",
        axum::routing::post(move |Json(request): Json<Value>| {
            let original = original.clone();
            async move {
                let call = &request["methodCalls"][0];
                let method = call[0].as_str().unwrap();
                let result = if method.ends_with("/set") {
                    // An acknowledgement alone does not prove the requested values persisted.
                    json!({"updated": {"singleton": null}})
                } else {
                    json!({"list": [original]})
                };
                Json(json!({"methodResponses": [[method, result, "0"]]}))
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let mut app = Arc::try_unwrap(state()).ok().unwrap();
    app.db = db.clone();
    app.settings.stalwart.base_url = format!("http://{address}").parse().unwrap();
    app.stalwart = Stalwart::new(&app.settings.stalwart).unwrap();
    let mut submitted = body();
    submitted.enable = false;
    let result = save_spam_settings(
        State(Arc::new(app)),
        operator(Role::ServerAdmin),
        Json(submitted),
    )
    .await;
    let outcome: String =
        sqlx::query_scalar("SELECT outcome FROM audit_log WHERE action = 'spam.settings.update'")
            .fetch_one(&db)
            .await
            .unwrap();
    server.abort();
    db.close().await;
    // Schema is generated from a fixed prefix and ASCII alphanumerics.
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    assert!(
        result.is_err(),
        "an acknowledged but mismatching readback is not success"
    );
    assert_eq!(outcome, "error");
}

async fn singleton_wire_fixture(db: &sqlx::PgPool) -> RuleWireFixture {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let classifier: SpamClassifierPatch =
        serde_json::from_value(serde_json::to_value(SpamClassifier::native_defaults()).unwrap())
            .unwrap();
    let mut classifier = classifier.to_native_update().unwrap();
    classifier["id"] = json!("singleton");
    let stored = Arc::new(tokio::sync::Mutex::new(json!({
        "SpamClassifier": classifier,
        "SpamPyzor": {"id": "singleton", "enable": true, "host": "pyzor.example.org", "port": 24441,
            "timeout": 5000, "ratio": 0.2, "allowCount": 10, "blockCount": 5, "unknown": {"keep": true}},
        "SpamDnsblSettings": {"id": "singleton", "ipLimit": 50, "domainLimit": 50, "emailLimit": 50, "urlLimit": 50}
    })));
    let native = stored.clone();
    let fixture = axum::Router::new().route(
        "/jmap/",
        axum::routing::post(move |Json(request): Json<Value>| {
            let native = native.clone();
            async move {
                let call = &request["methodCalls"][0];
                let method = call[0].as_str().unwrap();
                let object = method
                    .strip_prefix("x:")
                    .unwrap()
                    .split('/')
                    .next()
                    .unwrap();
                let mut values = native.lock().await;
                let result = if method.ends_with("/set") {
                    let update = call[1]["update"]["singleton"].as_object().unwrap();
                    assert_eq!(
                        update.len(),
                        1,
                        "singleton PATCH must be dirty, not a projected replacement"
                    );
                    if update.contains_key("ratio") {
                        json!({"updated": {"singleton": null}})
                    } else {
                        values[object]
                            .as_object_mut()
                            .unwrap()
                            .extend(update.clone());
                        json!({"updated": {"singleton": null}})
                    }
                } else if object == "SpamDnsblServer" && method.ends_with("/query") {
                    json!({"ids": [], "total": 0})
                } else if object == "SpamDnsblServer" {
                    json!({"list": []})
                } else {
                    json!({"list": [values[object].clone()]})
                };
                Json(json!({"methodResponses": [[method, result, "0"]]}))
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let mut app = Arc::try_unwrap(state()).ok().unwrap();
    app.db = db.clone();
    app.settings.stalwart.base_url = format!("http://{address}").parse().unwrap();
    app.stalwart = Stalwart::new(&app.settings.stalwart).unwrap();
    RuleWireFixture {
        state: Arc::new(app),
        native: stored,
        server,
    }
}

#[tokio::test]
async fn typed_singleton_patches_write_only_submitted_fields_and_audit_results() {
    let (db, admin, schema) = rule_patch_database().await;
    let RuleWireFixture {
        state: app,
        native: stored,
        server,
    } = singleton_wire_fixture(&db).await;
    let fresh = patch_spam_classifier(
        State(app.clone()),
        operator(Role::ServerAdmin),
        Ok(Json(
            serde_json::from_value(json!({"train_frequency_ms": null})).unwrap(),
        )),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(fresh.settings.unwrap().train_frequency_ms, None);
    let fresh = patch_spam_pyzor(
        State(app.clone()),
        operator(Role::Admin),
        Ok(Json(
            serde_json::from_value(json!({"enable": false})).unwrap(),
        )),
    )
    .await
    .unwrap()
    .0;
    assert!(!fresh.settings.unwrap().enable);
    let result = patch_spam_pyzor(
        State(app.clone()),
        operator(Role::ServerAdmin),
        Ok(Json(serde_json::from_value(json!({"ratio": 0.5})).unwrap())),
    )
    .await;
    assert!(result.is_err());
    let fresh = patch_dnsbl_settings(
        State(app),
        operator(Role::ServerAdmin),
        Ok(Json(serde_json::from_value(json!({"ip": 1})).unwrap())),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(fresh.settings.unwrap().ip, 1);
    assert_eq!(
        stored.lock().await["SpamPyzor"]["unknown"],
        json!({"keep": true})
    );
    let outcomes: Vec<String> = sqlx::query_scalar("SELECT outcome FROM audit_log ORDER BY id")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(outcomes, ["ok", "ok", "error", "ok"]);
    server.abort();
    db.close().await;
    // Schema is generated from a fixed prefix and ASCII alphanumerics.
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}
