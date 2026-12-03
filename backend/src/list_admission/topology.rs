//! Serialize topology transitions through a temporary restrictive union.

use serde_json::{Map, Value};

use super::{
    Metadata, NativeState, SCRIPT_NAME, body, compiler, drift, reload, save_script,
    script_contents, script_named, snapshot, snapshot_revision, unknown, unsupported, verify,
};
use crate::app::AdminState;
use crate::auth::{Capability, Operator};
use crate::error::{AppError, AppResult};

const MAX_UNION_RULES: usize = 512;
const MAX_UNION_BODY: usize = 64 * 1024;
const MAX_SCRIPT: usize = 128 * 1024;

/// A failed or interrupted transition can leave a restrictive, visibly drifted
/// native script. An administrator must reconcile it; it is never auto-rolled back.
pub(crate) struct Transition {
    base: NativeState,
    prospective: Vec<Value>,
    id: String,
    union: String,
    warning_count: u32,
}

fn require_transition_capabilities(op: &Operator) -> AppResult<()> {
    op.require(Capability::ManageServer)?;
    op.require(Capability::RunServerActions)
}

fn union_script(metadata: &Metadata, old: &str, next: &str) -> AppResult<String> {
    let (header, old_rules) = old.split_once('\n').ok_or_else(unsupported)?;
    let (next_header, next_rules) = next.split_once('\n').ok_or_else(unsupported)?;
    if header != next_header || !header.starts_with("require ") {
        return Err(unsupported());
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut combined = format!("{header}\n");
    for rule in old_rules.lines().chain(next_rules.lines()) {
        if !rule.starts_with("if ") || !seen.insert(rule) {
            if !rule.starts_with("if ") {
                return Err(unsupported());
            }
            continue;
        }
        if seen.len() > MAX_UNION_RULES {
            return Err(unsupported());
        }
        combined.push_str(rule);
        combined.push('\n');
    }
    if combined.len() > MAX_UNION_BODY {
        return Err(unsupported());
    }
    let result = format!(
        "{}{}\n{}",
        super::MARKER,
        serde_json::to_string(metadata).map_err(AppError::internal)?,
        combined
    )
    .trim()
    .to_owned();
    if result.len() > MAX_SCRIPT {
        return Err(unsupported());
    }
    Ok(result)
}

fn expected_revision(base: &NativeState, lists: &[Value], contents: &str) -> AppResult<String> {
    let mut scripts = base.scripts.clone();
    let main = scripts
        .iter_mut()
        .find(|s| {
            s["name"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(SCRIPT_NAME))
        })
        .ok_or_else(drift)?;
    main["contents"] = Value::String(contents.to_owned());
    snapshot_revision(
        &serde_json::json!({"stage":base.stage,"scripts":scripts,"lists":lists,"domains":base.domains,"milters":base.milters,"hooks":base.hooks,"interpreter":base.interpreter,"authentication":base.authentication}),
    )
}

fn matches_list(actual: &Value, expected: &Value) -> bool {
    type AliasIdentity = (String, String, bool, Option<String>);
    fn aliases(value: &Value) -> Option<Vec<AliasIdentity>> {
        let mut result = Vec::new();
        for alias in value.as_object()?.values() {
            let description = match alias.get("description") {
                None | Some(Value::Null) => None,
                Some(Value::String(value)) => Some(value.clone()),
                _ => return None,
            };
            result.push((
                alias.get("name")?.as_str()?.to_owned(),
                alias.get("domainId")?.as_str()?.to_owned(),
                alias.get("enable")?.as_bool()?,
                description,
            ));
        }
        result.sort();
        Some(result)
    }
    [
        "id",
        "name",
        "domainId",
        "emailAddress",
        "description",
        "recipients",
    ]
    .iter()
    .all(|key| actual.get(*key) == expected.get(*key))
        && aliases(&actual["aliases"])
            .zip(aliases(&expected["aliases"]))
            .is_some_and(|(a, b)| a == b)
}

fn matches_topology(actual: &[Value], expected: &[Value], id: &str) -> bool {
    actual.len() == expected.len()
        && expected.iter().all(|item| {
            let Some(item_id) = item["id"].as_str() else {
                return false;
            };
            let Some(found) = actual
                .iter()
                .find(|value| value["id"].as_str() == Some(item_id))
            else {
                return false;
            };
            if item_id == id {
                matches_list(found, item)
            } else {
                found == item
            }
        })
}

pub(crate) enum Change<'a> {
    Create(Value),
    Update {
        id: &'a str,
        current: &'a Value,
        patch: &'a Map<String, Value>,
    },
    Delete(&'a str),
}

/// Caller holds the admission lock from before this call through finalization.
pub(crate) async fn prepare_update(
    state: &AdminState,
    op: &Operator,
    id: &str,
    current: &Value,
    patch: &Map<String, Value>,
) -> AppResult<Option<Transition>> {
    let base = snapshot(state).await?;
    let compiled = verify(&base)?;
    let Some(metadata) = &base.metadata else {
        return Ok(None);
    };
    let mut prospective = base.lists.clone();
    apply(&mut prospective, Change::Update { id, current, patch })?;
    let next = compiler::compile(&prospective, &base.domains, &metadata.policies)
        .map_err(|_| topology_conflict())?;
    let previous = compiled.ok_or_else(drift)?;
    if previous.body == next.body {
        return Ok(None);
    }

    // Permission checks precede every native write, including the temporary union.
    require_transition_capabilities(op)?;
    let union = union_script(metadata, &previous.body, &next.body)?;
    let check = snapshot(state).await?;
    super::require_revision(&check.revision, &base.revision)?;
    let main = script_named(&base.scripts, SCRIPT_NAME)?.ok_or_else(drift)?;
    save_script(state, Some(main), SCRIPT_NAME, &union)
        .await
        .map_err(|_| unknown())?;
    let expected = expected_revision(&base, &base.lists, &union).map_err(|_| unknown())?;
    let saved = snapshot(state).await.map_err(|_| unknown())?;
    if saved.revision != expected
        || script_contents(
            script_named(&saved.scripts, SCRIPT_NAME)
                .map_err(|_| unknown())?
                .ok_or_else(unknown)?,
        )
        .map_err(|_| unknown())?
            != union
    {
        return Err(unknown());
    }
    let warning_count = reload(state).await.map_err(|_| unknown())?;
    let activated = snapshot(state).await.map_err(|_| unknown())?;
    if activated.revision != expected {
        return Err(unknown());
    }
    Ok(Some(Transition {
        base,
        prospective,
        id: id.to_owned(),
        union,
        warning_count,
    }))
}

/// Recompile only after the native update is acknowledged and its exact topology is observed.
pub(crate) async fn finalize_update(state: &AdminState, transition: Transition) -> AppResult<u32> {
    let actual = snapshot(state).await.map_err(|_| unknown())?;
    if !matches_topology(&actual.lists, &transition.prospective, &transition.id)
        || actual.revision
            != expected_revision(&transition.base, &actual.lists, &transition.union)
                .map_err(|_| unknown())?
    {
        return Err(unknown());
    }
    let metadata = transition.base.metadata.as_ref().ok_or_else(unknown)?;
    let (final_script, _) =
        body(metadata, &actual.lists, &actual.domains).map_err(|_| unknown())?;
    let main = script_named(&actual.scripts, SCRIPT_NAME)
        .map_err(|_| unknown())?
        .ok_or_else(unknown)?;
    save_script(state, Some(main), SCRIPT_NAME, &final_script)
        .await
        .map_err(|_| unknown())?;
    let expected =
        expected_revision(&transition.base, &actual.lists, &final_script).map_err(|_| unknown())?;
    let saved = snapshot(state).await.map_err(|_| unknown())?;
    if saved.revision != expected {
        return Err(unknown());
    }
    verify(&saved).map_err(|_| unknown())?;
    let final_warnings = reload(state).await.map_err(|_| unknown())?;
    let active = snapshot(state).await.map_err(|_| unknown())?;
    if active.revision != expected {
        return Err(unknown());
    }
    verify(&active).map_err(|_| unknown())?;
    transition
        .warning_count
        .checked_add(final_warnings)
        .ok_or_else(unknown)
}

/// A failed update may still be in flight. Observe once, never replay or relax the union.
pub(crate) async fn uncertain_update(state: &AdminState) -> AppError {
    state.directory.invalidate().await;
    if snapshot(state).await.is_err() {
        tracing::warn!("could not observe uncertain list update; restrictive union remains active");
    }
    unknown()
}

/// Never invoke finalization when the already-issued native mutation is uncertain.
pub(crate) async fn finish_after_update<F, Fut, O, Observation>(
    result: AppResult<Value>,
    finalize: F,
    observe_uncertain: O,
) -> AppResult<u32>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = AppResult<u32>>,
    O: FnOnce() -> Observation,
    Observation: std::future::Future<Output = AppError>,
{
    match result {
        Ok(_) => finalize().await,
        Err(_) => Err(observe_uncertain().await),
    }
}

/// Caller must hold the list-admission advisory lock through the native write.
pub(crate) async fn guard(state: &AdminState, change: Change<'_>) -> AppResult<()> {
    let native = snapshot(state).await?;
    let compiled = verify(&native)?;
    let Some(metadata) = &native.metadata else {
        return Ok(());
    };
    let mut lists = native.lists.clone();
    apply(&mut lists, change)?;
    let prospective = compiler::compile(&lists, &native.domains, &metadata.policies)
        .map_err(|_| topology_conflict())?;
    if compiled.ok_or_else(drift)?.body != prospective.body {
        return Err(topology_conflict());
    }
    Ok(())
}

fn topology_conflict() -> AppError {
    AppError::conflict(
        "lists.admission_topology",
        "This change would alter mailing list admission coverage; remove the affected restrictions before changing the topology",
    )
}

pub(crate) fn outcome_unknown() -> AppError {
    unknown()
}

fn native_alias_defaults(aliases: &mut Value) -> AppResult<()> {
    for alias in aliases
        .as_object_mut()
        .ok_or_else(unsupported)?
        .values_mut()
    {
        let object = alias.as_object_mut().ok_or_else(unsupported)?;
        object.entry("enable").or_insert(Value::Bool(true));
    }
    Ok(())
}

fn apply(lists: &mut Vec<Value>, change: Change<'_>) -> AppResult<()> {
    match change {
        Change::Create(mut list) => {
            native_alias_defaults(list.get_mut("aliases").ok_or_else(unsupported)?)?;
            lists.push(list);
        }
        Change::Delete(id) => {
            let index = lists
                .iter()
                .position(|item| item["id"].as_str() == Some(id))
                .ok_or(AppError::NotFound("mailing list"))?;
            lists.remove(index);
        }
        Change::Update { id, current, patch } => {
            let list = lists
                .iter_mut()
                .find(|item| item["id"].as_str() == Some(id))
                .ok_or(AppError::NotFound("mailing list"))?;
            // Do not evaluate a patch against a stale native object.
            for field in [
                "id",
                "name",
                "domainId",
                "emailAddress",
                "aliases",
                "recipients",
            ] {
                if list.get(field) != current.get(field) {
                    return Err(drift());
                }
            }
            for (key, value) in patch {
                if key == "description" {
                    list["description"] = value.clone();
                    continue;
                }
                if key == "aliases" {
                    let mut aliases = value.clone();
                    native_alias_defaults(&mut aliases)?;
                    list["aliases"] = aliases;
                    continue;
                }
                let encoded = key.strip_prefix("recipients/").ok_or_else(unsupported)?;
                let address = encoded.replace("~1", "/").replace("~0", "~");
                let recipients = list
                    .get_mut("recipients")
                    .and_then(Value::as_object_mut)
                    .ok_or_else(unsupported)?;
                if value.is_null() {
                    recipients.remove(&address);
                } else if value == &Value::Bool(true) {
                    recipients.insert(address, value.clone());
                } else {
                    return Err(unsupported());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::fmt::Write as _;

    fn list(id: &str, recipients: &Value) -> Value {
        json!({"id":id,"name":id,"domainId":"d","emailAddress":format!("{id}@example.com"),"aliases":{},"recipients":recipients})
    }

    fn domain() -> Value {
        json!({"id":"d","name":"example.com","aliases":{},"enable":true,"catchAllAddress":null,"subAddressing":{"@type":"Disabled"}})
    }

    fn restrictive_metadata() -> Metadata {
        let parent = serde_json::from_value(
            json!({"mode":"authenticated","allow":["a@example.com"],"deny":[]}),
        )
        .unwrap();
        let child = serde_json::from_value(
            json!({"mode":"authenticated","allow":["b@example.com"],"deny":[]}),
        )
        .unwrap();
        Metadata {
            version: 1,
            original_script: json!({"match":{},"else":"false"}),
            policies: BTreeMap::from([("parent".into(), parent), ("child".into(), child)]),
        }
    }

    fn rules(body: &str) -> std::collections::BTreeSet<&str> {
        body.lines()
            .filter(|line| line.starts_with("if "))
            .collect()
    }

    #[test]
    fn alias_addition_and_removal_keep_both_coverages_in_union() {
        let meta = restrictive_metadata();
        let original = list("parent", &json!({}));
        let child = list("child", &json!({}));
        let before = compiler::compile(
            &[original.clone(), child.clone()],
            &[domain()],
            &meta.policies,
        )
        .unwrap()
        .body;
        let mut changed = vec![original.clone(), child];
        let patch = Map::from_iter([(
            "aliases".into(),
            json!({"0":{"name":"alias","domainId":"d"}}),
        )]);
        apply(
            &mut changed,
            Change::Update {
                id: "parent",
                current: &original,
                patch: &patch,
            },
        )
        .unwrap();
        let after = compiler::compile(&changed, &[domain()], &meta.policies)
            .unwrap()
            .body;
        for (old, next) in [(&before, &after), (&after, &before)] {
            let union = union_script(&meta, old, next).unwrap();
            assert!(rules(old).is_subset(&rules(&union)));
            assert!(rules(next).is_subset(&rules(&union)));
            assert!(union.contains("alias@example.com"));
        }
    }

    #[test]
    fn nested_member_change_intersects_old_and_new_restrictions() {
        let meta = restrictive_metadata();
        let parent = list("parent", &json!({}));
        let child = list("child", &json!({}));
        let before = compiler::compile(
            &[parent.clone(), child.clone()],
            &[domain()],
            &meta.policies,
        )
        .unwrap()
        .body;
        let mut changed = vec![parent.clone(), child];
        let patch = Map::from_iter([("recipients/child@example.com".into(), Value::Bool(true))]);
        apply(
            &mut changed,
            Change::Update {
                id: "parent",
                current: &parent,
                patch: &patch,
            },
        )
        .unwrap();
        let after = compiler::compile(&changed, &[domain()], &meta.policies)
            .unwrap()
            .body;
        let union = union_script(&meta, &before, &after).unwrap();
        assert!(rules(&before).is_subset(&rules(&union)));
        assert!(rules(&after).is_subset(&rules(&union)));
        assert!(
            union
                .lines()
                .any(|line| line.contains("parent@example.com") && line.contains("a@example.com"))
        );
        assert!(
            union
                .lines()
                .any(|line| line.contains("parent@example.com") && line.contains("b@example.com"))
        );
    }

    #[test]
    fn union_respects_rule_and_script_limits() {
        let meta = restrictive_metadata();
        let header = "require [\"envelope\", \"variables\", \"reject\"];\n";
        let mut oversized = header.to_owned();
        for i in 0..=MAX_UNION_RULES {
            writeln!(oversized, "if true {{ reject \"{i}\"; }}").unwrap();
        }
        assert!(union_script(&meta, header, &oversized).is_err());
        let long = format!(
            "{header}if true {{ reject \"{}\"; }}\n",
            "x".repeat(MAX_UNION_BODY)
        );
        assert!(union_script(&meta, header, &long).is_err());
    }

    #[test]
    fn protected_transition_requires_both_capabilities() {
        use crate::auth::{Delegation, Role};
        let mut op = Operator {
            user_id: 1,
            login: "test".into(),
            name: "test".into(),
            role: Role::Operator,
            delegation: None,
            csrf_token: String::new(),
            ip: None,
        };
        assert!(require_transition_capabilities(&op).is_err());
        op.role = Role::Admin;
        op.delegation = Some(Delegation {
            token_id: 1,
            capabilities: vec![Capability::ManageServer],
        });
        assert!(require_transition_capabilities(&op).is_err());
        op.delegation = None;
        assert!(require_transition_capabilities(&op).is_ok());
    }

    #[tokio::test]
    async fn uncertain_native_update_never_relaxes_union_or_replays() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let finalized = AtomicUsize::new(0);
        let observed = AtomicUsize::new(0);
        let result = finish_after_update(
            Err(AppError::upstream("ambiguous native response")),
            || async {
                finalized.fetch_add(1, Ordering::SeqCst);
                Ok(0)
            },
            || async {
                observed.fetch_add(1, Ordering::SeqCst);
                unknown()
            },
        )
        .await;
        assert_eq!(
            result.unwrap_err().code(),
            "lists.admission_outcome_unknown"
        );
        assert_eq!(finalized.load(Ordering::SeqCst), 0);
        assert_eq!(observed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn prospective_parent_changes_compiled_coverage() {
        let domain = json!({"id":"d","name":"example.com","aliases":{},"enable":true,"catchAllAddress":null,"subAddressing":{"@type":"Disabled"}});
        let policy =
            serde_json::from_value(json!({"mode":"authenticated","allow":[],"deny":[]})).unwrap();
        let policies = BTreeMap::from([("restricted".to_owned(), policy)]);
        let mut lists = vec![list("restricted", &json!({}))];
        let before = compiler::compile(&lists, std::slice::from_ref(&domain), &policies)
            .unwrap()
            .body;
        apply(
            &mut lists,
            Change::Create(list("parent", &json!({"restricted@example.com":true}))),
        )
        .unwrap();
        let after = compiler::compile(&lists, &[domain], &policies)
            .unwrap()
            .body;
        assert_ne!(before, after);
        assert!(after.contains("parent@example.com"));
    }

    #[test]
    fn patch_uses_native_pointer_escaping_and_rejects_stale_snapshot() {
        let current = list("a", &json!({"a/b~c@example.com":true}));
        let patch = Map::from_iter([("recipients/a~1b~0c@example.com".to_owned(), Value::Null)]);
        let mut lists = vec![current.clone()];
        apply(
            &mut lists,
            Change::Update {
                id: "a",
                current: &current,
                patch: &patch,
            },
        )
        .unwrap();
        assert_eq!(lists[0]["recipients"], json!({}));
        assert!(
            apply(
                &mut lists,
                Change::Update {
                    id: "a",
                    current: &current,
                    patch: &patch
                }
            )
            .is_err()
        );
    }

    #[test]
    fn open_lists_and_mailbox_members_leave_coverage_unchanged() {
        let domain = json!({"id":"d","name":"example.com","aliases":{},"enable":true,"catchAllAddress":null,"subAddressing":{"@type":"Disabled"}});
        let policy =
            serde_json::from_value(json!({"mode":"authenticated","allow":[],"deny":[]})).unwrap();
        let policies = BTreeMap::from([("restricted".to_owned(), policy)]);
        let current = list("restricted", &json!({}));
        let mut lists = vec![current.clone(), list("open", &json!({}))];
        let before = compiler::compile(&lists, std::slice::from_ref(&domain), &policies)
            .unwrap()
            .body;
        let patch = Map::from_iter([("recipients/user@example.com".to_owned(), Value::Bool(true))]);
        apply(
            &mut lists,
            Change::Update {
                id: "restricted",
                current: &current,
                patch: &patch,
            },
        )
        .unwrap();
        apply(&mut lists, Change::Delete("open")).unwrap();
        assert_eq!(
            before,
            compiler::compile(&lists, &[domain], &policies)
                .unwrap()
                .body
        );
        let mut aliases = json!({"0":{"name":"team","domainId":"d"}});
        native_alias_defaults(&mut aliases).unwrap();
        assert_eq!(aliases["0"]["enable"], true);
    }

    #[test]
    fn finalization_requires_exact_observed_topology() {
        let expected = vec![list("parent", &json!({})), list("child", &json!({}))];
        let mut actual = expected.clone();
        assert!(matches_topology(&actual, &expected, "parent"));
        actual[0]["recipients"]["child@example.com"] = json!(true);
        assert!(!matches_topology(&actual, &expected, "parent"));
        actual = expected.clone();
        actual[1]["recipients"]["other@example.com"] = json!(true);
        assert!(!matches_topology(&actual, &expected, "parent"));
    }

    #[test]
    fn all_open_allows_create_and_delete() {
        let domain = json!({"id":"d","name":"example.com","aliases":{},"enable":true,"catchAllAddress":null,"subAddressing":{"@type":"Disabled"}});
        let policies = BTreeMap::new();
        let mut lists = vec![list("a", &json!({}))];
        let before = compiler::compile(&lists, std::slice::from_ref(&domain), &policies)
            .unwrap()
            .body;
        apply(
            &mut lists,
            Change::Create(list("b", &json!({"a@example.com":true}))),
        )
        .unwrap();
        apply(&mut lists, Change::Delete("a")).unwrap();
        assert_eq!(
            before,
            compiler::compile(&lists, &[domain], &policies)
                .unwrap()
                .body
        );
    }
}
