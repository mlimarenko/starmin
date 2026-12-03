//! Compile a directory snapshot into a bounded, lookup-free RCPT policy.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::Value;

use super::SenderPolicy;
use crate::error::{AppError, AppResult};

const MAX_OBJECTS: usize = 4096;
const MAX_RULES: usize = 512;
const MAX_MEMBERS: usize = 65_536;
const MAX_SCRIPT: usize = 64 * 1024;

pub(super) struct Compiled {
    pub(super) body: String,
    pub(super) inherited: BTreeMap<String, Vec<String>>,
}

fn unsupported() -> AppError {
    AppError::conflict(
        "lists.admission_unsupported",
        "Unsupported mailing list directory",
    )
}

fn field<'a>(v: &'a Value, name: &str) -> AppResult<&'a str> {
    v.get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(unsupported)
}

fn domain_name(s: &str) -> AppResult<String> {
    let s = s.to_ascii_lowercase();
    if s.len() > 253
        || !s.is_ascii()
        || !s.contains('.')
        || !s.split('.').all(|p| {
            !p.is_empty()
                && p.len() <= 63
                && !p.starts_with('-')
                && !p.ends_with('-')
                && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(unsupported());
    }
    Ok(s)
}

fn local_name(s: &str) -> AppResult<String> {
    let s = s.to_ascii_lowercase();
    if s.is_empty()
        || s.len() > 64
        || !s.is_ascii()
        || s.starts_with('.')
        || s.ends_with('.')
        || s.contains("..")
        || s.contains("${")
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'+-/=?^_`{|}~".contains(&b))
    {
        return Err(unsupported());
    }
    Ok(s)
}

fn address(s: &str) -> AppResult<String> {
    let (local, domain) = s.split_once('@').ok_or_else(unsupported)?;
    let result = format!("{}@{}", local_name(local)?, domain_name(domain)?);
    if result.len() > 254 {
        return Err(unsupported());
    }
    Ok(result)
}

struct Domain {
    names: Vec<String>,
    plus: bool,
}

struct List {
    primary: String,
    addresses: BTreeSet<String>,
    members: Vec<String>,
}

fn sender_test(entry: &str) -> String {
    if let Some(domain) = entry.strip_prefix("*@") {
        format!("string :matches \"${{env.authenticated_as}}\" \"*@{domain}\"")
    } else {
        format!("string :is \"${{env.authenticated_as}}\" \"{entry}\"")
    }
}

fn any_sender(entries: &[String]) -> String {
    format!(
        "anyof ({})",
        entries
            .iter()
            .map(|s| sender_test(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn domain_map(domains: &[Value]) -> AppResult<BTreeMap<String, Domain>> {
    let mut by_domain = BTreeMap::new();
    let mut domain_names = BTreeSet::new();
    for d in domains {
        let id = field(d, "id")?.to_owned();
        if d.get("enable").and_then(Value::as_bool) != Some(true)
            || d.get("catchAllAddress").is_none_or(|v| !v.is_null())
            || d.get("directoryId").is_some_and(|v| !v.is_null())
        {
            return Err(unsupported());
        }
        let plus = match d
            .get("subAddressing")
            .and_then(|v| v.get("@type"))
            .and_then(Value::as_str)
        {
            Some("Enabled") => true,
            Some("Disabled") => false,
            _ => return Err(unsupported()),
        };
        let mut names = vec![domain_name(field(d, "name")?)?];
        for (name, enabled) in d
            .get("aliases")
            .and_then(Value::as_object)
            .ok_or_else(unsupported)?
        {
            if enabled.as_bool() != Some(true) {
                return Err(unsupported());
            }
            names.push(domain_name(name)?);
        }
        for name in &names {
            if !domain_names.insert(name.clone()) {
                return Err(unsupported());
            }
            if domain_names.len() > MAX_RULES {
                return Err(unsupported());
            }
        }
        if by_domain.insert(id, Domain { names, plus }).is_some() {
            return Err(unsupported());
        }
    }
    Ok(by_domain)
}

/// The snapshot must include the requested native fields, even when empty.
pub(super) fn compile(
    lists: &[Value],
    domains: &[Value],
    policies: &BTreeMap<String, SenderPolicy>,
) -> AppResult<Compiled> {
    if lists.len() > MAX_OBJECTS || domains.len() > MAX_OBJECTS || policies.len() > MAX_OBJECTS {
        return Err(unsupported());
    }
    let by_domain = domain_map(domains)?;
    let mut by_id = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut plus_addresses = BTreeSet::new();
    let mut member_count = 0usize;
    for item in lists {
        let id = field(item, "id")?.to_owned();
        let mut addresses = BTreeSet::new();
        let mut add = |name: &str, domain_id: &str| -> AppResult<()> {
            let domain = by_domain.get(domain_id).ok_or_else(unsupported)?;
            let local = local_name(name)?;
            // A plus in a stored name is unreachable when subaddressing is enabled.
            if domain.plus && local.contains('+') {
                return Err(unsupported());
            }
            for d in &domain.names {
                let a = format!("{local}@{d}");
                if !addresses.insert(a.clone()) || owners.insert(a.clone(), id.clone()).is_some() {
                    return Err(unsupported());
                }
                if owners.len() > MAX_RULES {
                    return Err(unsupported());
                }
                if domain.plus {
                    plus_addresses.insert(a);
                }
            }
            Ok(())
        };
        let primary_domain = field(item, "domainId")?;
        let primary_name = field(item, "name")?;
        let expected = format!(
            "{}@{}",
            local_name(primary_name)?,
            by_domain.get(primary_domain).ok_or_else(unsupported)?.names[0]
        );
        if address(field(item, "emailAddress")?)? != expected {
            return Err(unsupported());
        }
        add(primary_name, primary_domain)?;
        for alias in item
            .get("aliases")
            .and_then(Value::as_object)
            .ok_or_else(unsupported)?
            .values()
        {
            match alias.get("enable").and_then(Value::as_bool) {
                Some(true) => add(field(alias, "name")?, field(alias, "domainId")?)?,
                Some(false) => {}
                None => return Err(unsupported()),
            }
        }
        let mut members = Vec::new();
        for (member, enabled) in item
            .get("recipients")
            .and_then(Value::as_object)
            .ok_or_else(unsupported)?
        {
            if enabled.as_bool() != Some(true) {
                return Err(unsupported());
            }
            members.push(address(member)?);
            member_count += 1;
            if member_count > MAX_MEMBERS {
                return Err(unsupported());
            }
        }
        if by_id
            .insert(
                id,
                List {
                    primary: expected,
                    addresses,
                    members,
                },
            )
            .is_some()
        {
            return Err(unsupported());
        }
    }
    if policies.keys().any(|id| !by_id.contains_key(id)) {
        return Err(unsupported());
    }
    generate(&by_id, &owners, &plus_addresses, policies)
}

fn generate(
    by_id: &BTreeMap<String, List>,
    owners: &BTreeMap<String, String>,
    plus_addresses: &BTreeSet<String>,
    policies: &BTreeMap<String, SenderPolicy>,
) -> AppResult<Compiled> {
    let mut inherited = BTreeMap::new();
    let mut body = String::from("require [\"envelope\", \"variables\", \"reject\"];\n");
    let mut rules = 0usize;
    for (root, list) in by_id {
        let mut seen = BTreeSet::from([root.clone()]);
        let mut pending = vec![root.clone()];
        while let Some(id) = pending.pop() {
            for member in &by_id[&id].members {
                if let Some(next) = owners.get(member)
                    && seen.insert(next.clone())
                {
                    pending.push(next.clone());
                }
            }
        }
        inherited.insert(
            root.clone(),
            seen.iter()
                .filter(|id| *id != root && policies.contains_key(*id))
                .map(|id| by_id[id].primary.clone())
                .collect(),
        );
        for id in &seen {
            let Some(SenderPolicy::Authenticated { allow, deny }) = policies.get(id) else {
                continue;
            };
            // Revalidate programmatically constructed policies as well as deserialized input.
            let valid = |entry: &String| -> bool {
                if let Some(d) = entry.strip_prefix("*@") {
                    domain_name(d).is_ok_and(|n| n == d)
                } else {
                    address(entry).is_ok_and(|a| a == *entry)
                }
            };
            if allow.len() > 256 || deny.len() > 256 || !allow.iter().chain(deny).all(valid) {
                return Err(unsupported());
            }
            for addr in &list.addresses {
                rules += 1;
                if rules > MAX_RULES {
                    return Err(unsupported());
                }
                let (local, domain) = addr.split_once('@').ok_or_else(unsupported)?;
                let target = if plus_addresses.contains(addr) {
                    let local = local.replace('?', "\\\\?");
                    format!(
                        "anyof (envelope :is \"to\" \"{addr}\", envelope :matches \"to\" \"{local}+*@{domain}\")"
                    )
                } else {
                    format!("envelope :is \"to\" \"{addr}\"")
                };
                let mut denied = vec![if allow.is_empty() {
                    "true".to_owned()
                } else {
                    format!("not {}", any_sender(allow))
                }];
                if !deny.is_empty() {
                    denied.push(any_sender(deny));
                }
                writeln!(body, "if allof ({target}, anyof ({})) {{ reject \"550 5.7.1 Mailing list sender not permitted\"; stop; }}", denied.join(", ")).expect("writing to a string cannot fail");
                if body.len() > MAX_SCRIPT {
                    return Err(unsupported());
                }
            }
        }
    }
    Ok(Compiled { body, inherited })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn domain() -> Value {
        json!({"id":"d", "name":"example.com", "aliases":{"example.org":true}, "enable":true,
            "catchAllAddress":null, "subAddressing":{"@type":"Enabled"}})
    }

    fn list(id: &str, members: &Value) -> Value {
        json!({"id":id,"name":id,"domainId":"d","emailAddress":format!("{id}@example.com"),
            "aliases":{},"recipients":members})
    }

    #[test]
    fn graph_cycles_aliases_and_deny_are_compiled() {
        let a = list("a", &json!({"b-alias@example.org":true}));
        let mut b = list("b", &json!({"a@example.com":true}));
        b["aliases"] = json!({"0":{"name":"b-alias","domainId":"d","enable":true},
            "1":{"name":"disabled","domainId":"d","enable":false}});
        let policy: SenderPolicy = serde_json::from_value(
            json!({"mode":"authenticated", "allow":["*@example.org"], "deny":["bad@example.org"]}),
        )
        .unwrap();
        let result = compile(
            &[a, b],
            &[domain()],
            &BTreeMap::from([("b".to_owned(), policy)]),
        )
        .unwrap();
        assert_eq!(result.inherited["a"], vec!["b@example.com"]);
        assert!(result.body.contains("a+*@example.org"));
        assert!(result.body.contains("bad@example.org"));
        assert!(
            result
                .body
                .contains("string :matches \"${env.authenticated_as}\" \"*@example.org\"")
        );
        assert!(!result.body.contains("disabled@example"));
    }

    #[test]
    fn rejects_unsupported_directory_and_sieve_interpolation() {
        let mut d = domain();
        d["catchAllAddress"] = json!("a@example.com");
        assert!(compile(&[list("a", &json!({}))], &[d], &BTreeMap::new()).is_err());
        let mut d = domain();
        d["subAddressing"] = json!({"@type":"Custom"});
        assert!(compile(&[list("a", &json!({}))], &[d], &BTreeMap::new()).is_err());
        assert!(compile(&[list("${x}", &json!({}))], &[domain()], &BTreeMap::new()).is_err());
    }

    #[test]
    fn large_mailbox_membership_does_not_consume_rule_budget() {
        let members: serde_json::Map<String, Value> = (0..700)
            .map(|index| (format!("user{index}@example.com"), json!(true)))
            .collect();
        let policy: SenderPolicy =
            serde_json::from_value(json!({"mode":"authenticated", "allow":[], "deny":[]})).unwrap();
        assert!(
            compile(
                &[list("a", &Value::Object(members))],
                &[domain()],
                &BTreeMap::from([("a".to_owned(), policy)])
            )
            .is_ok()
        );
    }
}
