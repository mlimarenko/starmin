//! Opt-in contract proof against the pinned dedicated disposable Stalwart container.
//! See ../README.md. Never point this at an existing installation.

use super::*;
use crate::config::{MetricsSettings, StalwartSettings};

fn native_client() -> Stalwart {
    let source: Value = serde_json::from_str(include_str!("../../../deploy/stalwart/source.json"))
        .expect("native source descriptor");
    let expected_image = source["fixtureImage"]
        .as_str()
        .expect("pinned fixture image");
    let expected_version = source["version"].as_str().expect("pinned native version");
    let container = std::env::var("STARMIN_NATIVE_CONTAINER").expect("dedicated container name");
    assert!(
        container.starts_with("starmin-spam-editors-native-"),
        "use a uniquely named test container"
    );
    let image = std::process::Command::new("docker")
        .args(["inspect", "--format", "{{.Config.Image}}", &container])
        .output()
        .unwrap();
    assert!(image.status.success());
    assert_eq!(
        String::from_utf8(image.stdout).unwrap().trim(),
        expected_image
    );
    let version = std::process::Command::new("docker")
        .args(["exec", &container, "/usr/local/bin/stalwart", "--version"])
        .output()
        .unwrap();
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        expected_version
    );
    let base_url: url::Url = std::env::var("STARMIN_NATIVE_URL")
        .expect("dedicated loopback URL")
        .parse()
        .unwrap();
    assert_eq!(base_url.host_str(), Some("127.0.0.1"));
    assert_eq!(base_url.scheme(), "http");
    let binding = std::process::Command::new("docker")
        .args(["port", &container, "8080/tcp"])
        .output()
        .unwrap();
    assert!(binding.status.success());
    assert_eq!(
        String::from_utf8(binding.stdout).unwrap().trim(),
        format!("127.0.0.1:{}", base_url.port().unwrap())
    );
    assert_eq!(
        std::env::var("STARMIN_NATIVE_DISPOSABLE").as_deref(),
        Ok("1")
    );
    Stalwart::new(&StalwartSettings {
        base_url,
        connect_to: None,
        username: "admin".into(),
        password_file: std::env::var("STARMIN_NATIVE_PASSWORD_FILE")
            .expect("password file")
            .into(),
        metrics: MetricsSettings::default(),
    })
    .unwrap()
}

async fn native_rule_contract(client: &Stalwart, id: &str) -> AppResult<()> {
    let before = client
        .manage("x:SpamRule/get", json!({"ids": [id]}))
        .await?;
    let patch: SpamRulePatch =
        serde_json::from_value(json!({"enable": false})).map_err(AppError::internal)?;
    let fresh = update_rule(client, id, patch.to_native_update()?).await?;
    if fresh.enable || fresh.description.as_deref() != Some("Native proof") || fresh.priority != 500
    {
        return Err(AppError::upstream(
            "Enable-only patch did not preserve rule metadata",
        ));
    }
    let patch: SpamRulePatch =
        serde_json::from_value(json!({"description": null, "priority": -99999}))
            .map_err(AppError::internal)?;
    let fresh = update_rule(client, id, patch.to_native_update()?).await?;
    if fresh.enable || fresh.description.is_some() || fresh.priority != -99999 {
        return Err(AppError::upstream(
            "Nullable description and signed priority did not round-trip",
        ));
    }
    let patch: SpamRulePatch = serde_json::from_value(json!({
        "description": "Updated native proof", "priority": 99999, "enable": true
    }))
    .map_err(AppError::internal)?;
    let fresh = update_rule(client, id, patch.to_native_update()?).await?;
    if !fresh.enable
        || fresh.description.as_deref() != Some("Updated native proof")
        || fresh.priority != 99999
    {
        return Err(AppError::upstream(
            "Rule description and upper priority bound did not round-trip",
        ));
    }
    let after = client
        .manage("x:SpamRule/get", json!({"ids": [id]}))
        .await?;
    for key in ["@type", "name", "condition"] {
        if before["list"][0][key] != after["list"][0][key] {
            return Err(AppError::upstream(format!(
                "Native rule patch changed {key}"
            )));
        }
    }
    if client
        .manage_set("SpamRule", json!({"update": {id: {"name": "RENAMED"}}}))
        .await
        .is_ok()
    {
        return Err(AppError::upstream("Native rule name was not immutable"));
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires a dedicated disposable native container and explicit credential-file inputs"]
async fn native_rule_metadata_patch_preserves_all_variants() {
    let client = native_client();
    for request in [
        json!({"create": null}),
        json!({"update": null}),
        json!({"destroy": null}),
        json!({"create": {}}),
        json!({"update": {}}),
        json!({"destroy": []}),
    ] {
        client
            .manage_set("SpamRule", request)
            .await
            .expect("native no-op set is valid");
    }
    for kind in ["Any", "Url", "Domain", "Email", "Ip", "Header", "Body"] {
        let suffix: String = crate::auth::random_token()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let created = client.manage_set("SpamRule", json!({"create": {"proof": {"@type": kind, "name": format!("STARMIN{suffix}").to_uppercase(), "enable": true, "description": "Native proof", "priority": 500, "condition": {"match": {}, "else": "true"}}}})).await.expect("create owned native rule");
        let id = created["created"]["proof"]["id"]
            .as_str()
            .expect("native created ID");
        let result = native_rule_contract(&client, id).await;
        // Cleanup precedes propagating contract errors, so rejected writes do not leak rules.
        let cleanup = client
            .manage_set("SpamRule", json!({"destroy": [id]}))
            .await;
        assert!(
            cleanup.unwrap()["destroyed"]
                .as_array()
                .unwrap()
                .contains(&json!(id))
        );
        result.unwrap();
    }
}

async fn native_collection_lifecycle(
    client: &Stalwart,
    object: SpamObject,
    create: Value,
    update: Value,
) -> AppResult<()> {
    let fresh = native_create(client, object, create).await?;
    let id = fresh["id"]
        .as_str()
        .ok_or_else(|| AppError::upstream("Missing created ID"))?;
    let result = async {
        native_update(client, object, id, update).await?;
        if matches!(object, SpamObject::Rule) {
            native_expression_rejection(client, id).await?;
        }
        Ok::<(), AppError>(())
    }
    .await;
    // Cleanup runs even after a failed patch/readback; never retry an uncertain creation.
    let cleanup = native_delete(client, object, id).await;
    result?;
    cleanup?;
    Ok(())
}

async fn native_expression_rejection(client: &Stalwart, id: &str) -> AppResult<()> {
    let before = native_read(client, SpamObject::Rule, id).await?;
    let patch: SpamRulePatch =
        serde_json::from_value(json!({"condition": {"branches": [], "otherwise": "("}})).unwrap();
    if native_update(client, SpamObject::Rule, id, patch.to_native_update()?)
        .await
        .is_ok()
    {
        return Err(AppError::upstream(
            "Native compiler accepted malformed expression syntax",
        ));
    }
    if native_read(client, SpamObject::Rule, id).await? != before {
        return Err(AppError::upstream(
            "Native compiler rejection changed stored rule",
        ));
    }
    Ok(())
}

fn unique_name() -> String {
    format!(
        "STARMIN{}",
        crate::auth::random_token()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    )
    .to_uppercase()
}

#[tokio::test]
#[ignore = "requires a dedicated disposable native container and explicit credential-file inputs"]
async fn native_typed_spam_collections_and_singletons_round_trip() {
    let client = native_client();
    let expression = SpamExpression {
        branches: vec![SpamExpressionBranch {
            condition: "true".into(),
            value: "'EXAMPLE'".into(),
        }],
        otherwise: "'OTHER'".into(),
    };
    for kind in [
        SpamRuleKind::Any,
        SpamRuleKind::Url,
        SpamRuleKind::Domain,
        SpamRuleKind::Email,
        SpamRuleKind::Ip,
        SpamRuleKind::Header,
        SpamRuleKind::Body,
    ] {
        let rule = SpamRuleCreate {
            kind,
            name: unique_name(),
            description: Some("Native proof".into()),
            enable: true,
            priority: 500,
            condition: expression.clone(),
        };
        let patch: SpamRulePatch = serde_json::from_value(
            json!({"condition": {"branches": [], "otherwise": "'CHANGED'"}}),
        )
        .unwrap();
        native_collection_lifecycle(
            &client,
            SpamObject::Rule,
            rule.to_native().unwrap(),
            patch.to_native_update().unwrap(),
        )
        .await
        .unwrap();
        let server = DnsblServerCreate {
            kind,
            name: unique_name(),
            description: None,
            enable: false,
            zone: SpamExpression {
                branches: vec![],
                otherwise: "'example.org'".into(),
            },
            tag: expression.clone(),
        };
        let patch: DnsblServerPatch = serde_json::from_value(json!({"enable": true})).unwrap();
        native_collection_lifecycle(
            &client,
            SpamObject::DnsblServer,
            server.to_native().unwrap(),
            patch.to_native_update().unwrap(),
        )
        .await
        .unwrap();
    }
    for kind in [
        SpamTagKind::Score,
        SpamTagKind::Discard,
        SpamTagKind::Reject,
    ] {
        let tag = SpamTagCreate {
            kind,
            tag: unique_name(),
            score: None,
        };
        let create = tag.to_native().unwrap();
        let patch: SpamTagPatch =
            serde_json::from_value(json!({"kind": "Score", "score": 1.5})).unwrap();
        native_collection_lifecycle(
            &client,
            SpamObject::Tag,
            create.clone(),
            patch.to_native_update(&create).unwrap(),
        )
        .await
        .unwrap();
    }
    let file = FileExtensionCreate {
        extension: unique_name(),
        content_types: vec!["application/octet-stream".into()],
        is_bad: false,
        is_archive: false,
        is_nz: false,
    };
    let patch: FileExtensionPatch =
        serde_json::from_value(json!({"content_types": [], "is_bad": true})).unwrap();
    native_collection_lifecycle(
        &client,
        SpamObject::Extension,
        file.to_native().unwrap(),
        patch.to_native_update().unwrap(),
    )
    .await
    .unwrap();
    native_singleton_contract(&client).await.unwrap();
}

async fn native_singleton_contract(client: &Stalwart) -> AppResult<()> {
    // This test is exclusively for a disposable container: it deliberately configures singletons.
    let dns: DnsblSettingsPatch =
        serde_json::from_value(json!({"ip": 1, "domain": 2, "email": 3, "url": 4})).unwrap();
    let value = native_update(
        client,
        SpamObject::DnsblSettings,
        SINGLETON_ID,
        dns.to_native_update()?,
    )
    .await?;
    DnsblSettings::from_native(&value)?;
    let pyzor: SpamPyzorPatch = serde_json::from_value(
        json!({"enable": false, "host": "pyzor.example.org", "port": 24441,
        "timeout_ms": 5000, "ratio": 0.2, "allow_count": 10, "block_count": 5}),
    )
    .unwrap();
    let value = native_update(
        client,
        SpamObject::Pyzor,
        SINGLETON_ID,
        pyzor.to_native_update()?,
    )
    .await?;
    SpamPyzor::from_native(&value)?;
    for model in [
        json!({"kind": "Disabled"}),
        serde_json::to_value(SpamClassifier::native_defaults().model).unwrap(),
        json!({"kind": "FtrlCcfh", "feature_l2_normalize": true, "feature_log_scale": true,
            "parameters": {"alpha": 2.0, "beta": 1.0, "l1_ratio": 0.001, "l2_ratio": 0.0001, "num_features": "20"},
            "indicator_parameters": {"alpha": 2.0, "beta": 1.0, "l1_ratio": 0.001, "l2_ratio": 0.0001, "num_features": "18"}}),
    ] {
        let patch: SpamClassifierPatch =
            serde_json::from_value(json!({"model": model, "train_frequency_ms": null})).unwrap();
        let value = native_update(
            client,
            SpamObject::Classifier,
            SINGLETON_ID,
            patch.to_native_update()?,
        )
        .await?;
        SpamClassifier::from_native(&value)?;
    }
    Ok(())
}
