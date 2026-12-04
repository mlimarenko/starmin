//! Stalwart directory (accounts, mailing lists, domains) in the shape the panel needs.
//!
//! Stalwart's `filter.text` matches whole words only, while operators search by substring;
//! so the full lists (thousands of objects at most) are read and cached for `TTL`, and every
//! change invalidates the cache.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::error::{AppError, AppResult};
use crate::stalwart::{As, MANAGEMENT, Stalwart};

const TTL: Duration = Duration::from_secs(30);
/// Objects per `get` call: Stalwart limits how many ids one call may request.
const BATCH: usize = 250;

pub(crate) const ACCOUNT_PROPERTIES: &[&str] = &[
    "name",
    "domainId",
    "emailAddress",
    "description",
    "@type",
    "usedDiskQuota",
    "quotas",
    "permissions",
    "aliases",
    "createdAt",
    "memberGroupIds",
    "roles",
];
/// Native fields of a Resource account. They exist from Stalwart 1.2.2, where
/// `x:Account` gained the `Resource` variant; the pinned fixture image uses a newer release.
pub(crate) const RESOURCE_PROPERTIES: &[&str] = &[
    "name",
    "domainId",
    "emailAddress",
    "description",
    "@type",
    "aliases",
    "createdAt",
    "kind",
    "capacity",
    "location",
    "booking",
    "delegateIds",
];
pub(crate) const LIST_PROPERTIES: &[&str] = &[
    "name",
    "domainId",
    "emailAddress",
    "description",
    "recipients",
    "aliases",
];

type Slot = Mutex<Option<(Instant, Vec<Value>)>>;

#[derive(Default)]
pub(crate) struct Directory {
    accounts: Slot,
    resources: Slot,
    lists: Slot,
    domains: Slot,
}

/// Domain id → domain name.
pub(crate) type Domains = BTreeMap<String, String>;

impl Directory {
    pub(crate) async fn accounts(&self, stalwart: &Stalwart) -> AppResult<Vec<Value>> {
        cached(&self.accounts, || {
            load_all(stalwart, "Account", ACCOUNT_PROPERTIES)
        })
        .await
    }

    pub(crate) async fn lists(&self, stalwart: &Stalwart) -> AppResult<Vec<Value>> {
        cached(&self.lists, || {
            load_all(stalwart, "MailingList", LIST_PROPERTIES)
        })
        .await
    }

    /// Resource accounts only. Stalwart's query filter resolves the native `@type` variant,
    /// so a version without `Resource` rejects the request instead of returning a wrong set.
    pub(crate) async fn resources(&self, stalwart: &Stalwart) -> AppResult<Vec<Value>> {
        cached(&self.resources, || {
            load_filtered(
                stalwart,
                "Account",
                json!({ "@type": "Resource" }),
                RESOURCE_PROPERTIES,
            )
        })
        .await
    }

    pub(crate) async fn domains(&self, stalwart: &Stalwart) -> AppResult<Domains> {
        let all = cached(&self.domains, || load_all(stalwart, "Domain", &["name"])).await?;
        Ok(all
            .iter()
            .filter_map(|d| {
                Some((
                    d["id"].as_str()?.to_owned(),
                    d["name"].as_str()?.to_lowercase(),
                ))
            })
            .collect())
    }

    /// Resolve a domain name to its id.
    pub(crate) async fn domain_id(&self, stalwart: &Stalwart, name: &str) -> AppResult<String> {
        let name = name.trim().to_lowercase();
        self.domains(stalwart)
            .await?
            .into_iter()
            .find(|(_, n)| *n == name)
            .map(|(id, _)| id)
            .ok_or_else(|| {
                AppError::invalid(
                    "domain.unknown",
                    format!("domain {name} is not configured in Stalwart"),
                )
            })
    }

    /// Drop cached lists after a change.
    pub(crate) async fn invalidate(&self) {
        *self.accounts.lock().await = None;
        *self.resources.lock().await = None;
        *self.lists.lock().await = None;
        *self.domains.lock().await = None;
    }

    /// Who uses an address (account, its alias, mailing list, list alias) — for uniqueness checks.
    pub(crate) async fn owner_of(
        &self,
        stalwart: &Stalwart,
        address: &str,
    ) -> AppResult<Option<String>> {
        let address = address.to_lowercase();
        let domains = self.domains(stalwart).await?;
        for (kind, objects) in [
            ("account", self.accounts(stalwart).await?),
            ("mailing list", self.lists(stalwart).await?),
        ] {
            if let Some(o) = objects
                .iter()
                .find(|o| addresses_of(o, &domains).contains(&address))
            {
                return Ok(Some(format!(
                    "{kind} {}",
                    o["emailAddress"].as_str().unwrap_or_default()
                )));
            }
        }
        Ok(None)
    }

    /// Fail with `address.taken` if the address is already used.
    pub(crate) async fn ensure_free(&self, stalwart: &Stalwart, address: &str) -> AppResult<()> {
        match self.owner_of(stalwart, address).await? {
            Some(owner) => Err(AppError::conflict(
                "address.taken",
                format!("{address} is already used by {owner}"),
            )),
            None => Ok(()),
        }
    }
}

async fn cached<F, Fut>(slot: &Slot, load: F) -> AppResult<Vec<Value>>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = AppResult<Vec<Value>>>,
{
    let mut guard = slot.lock().await;
    if let Some((at, items)) = guard.as_ref()
        && at.elapsed() < TTL
    {
        return Ok(items.clone());
    }
    let items = load().await?;
    *guard = Some((Instant::now(), items.clone()));
    Ok(items)
}

/// Read every object of a type, sorted by email address (or name).
pub(crate) async fn load_all(
    stalwart: &Stalwart,
    object: &str,
    properties: &[&str],
) -> AppResult<Vec<Value>> {
    load_filtered(stalwart, object, json!({}), properties).await
}

/// Read the objects matching one native filter, sorted by email address (or name).
async fn load_filtered(
    stalwart: &Stalwart,
    object: &str,
    filter: Value,
    properties: &[&str],
) -> AppResult<Vec<Value>> {
    // A paged query without a sort returns pages in unstable order (duplicates and gaps);
    // without `limit` Stalwart returns all ids in one response.
    let query = stalwart
        .manage(
            &format!("x:{object}/query"),
            json!({ "filter": filter, "calculateTotal": true }),
        )
        .await?;
    let ids = query["ids"].as_array().cloned().unwrap_or_default();
    if let Some(total) = query["total"].as_u64()
        && total != ids.len() as u64
    {
        return Err(AppError::upstream(format!(
            "x:{object}/query returned {} of {total} ids",
            ids.len()
        )));
    }
    let calls: Vec<Value> = ids
        .chunks(BATCH)
        .enumerate()
        .map(|(i, chunk)| json!([format!("x:{object}/get"), { "ids": chunk, "properties": properties }, i.to_string()]))
        .collect();
    let mut out = Vec::with_capacity(ids.len());
    for chunk in calls.chunks(8) {
        for response in stalwart
            .call(As::Service, &[MANAGEMENT], chunk.to_vec())
            .await?
        {
            out.extend(
                response["list"]
                    .as_array()
                    .cloned()
                    .ok_or_else(|| AppError::upstream(format!("empty x:{object}/get response")))?,
            );
        }
    }
    // Stalwart does not support sorting every object type (mailing lists cannot be sorted by name).
    out.sort_by_key(sort_key);
    Ok(out)
}

fn sort_key(v: &Value) -> String {
    // Lowercased email address, or the name for objects without one (domains).
    v["emailAddress"]
        .as_str()
        .or(v["name"].as_str())
        .unwrap_or_default()
        .to_lowercase()
}

/// All addresses of an object: primary and aliases.
pub(crate) fn addresses_of(object: &Value, domains: &Domains) -> Vec<String> {
    let mut out: Vec<String> = object["emailAddress"]
        .as_str()
        .map(str::to_lowercase)
        .into_iter()
        .collect();
    out.extend(alias_addresses(object, domains));
    out
}

/// Alias addresses of an object (`name@domain`), sorted.
pub(crate) fn alias_addresses(object: &Value, domains: &Domains) -> Vec<String> {
    let mut names: Vec<String> = object["aliases"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .filter_map(|a| {
            let domain = domains.get(a["domainId"].as_str()?)?;
            Some(format!("{}@{domain}", a["name"].as_str()?.to_lowercase()))
        })
        .collect();
    names.sort();
    names
}

/// Local part of an address: ASCII letters, digits, `.`, `-`, `_`; `+` is reserved for sub-addressing.
pub(crate) fn validate_local_part(name: &str) -> AppResult<String> {
    let name = name.trim().to_lowercase();
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'));
    if ok {
        Ok(name)
    } else {
        Err(AppError::invalid(
            "validation.local_part",
            format!("invalid address name: {name:?}"),
        ))
    }
}

/// A full recipient address (mailing list members, forwarding targets).
pub(crate) fn validate_address(address: &str) -> AppResult<String> {
    let address = address.trim().to_lowercase();
    let valid = address.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
            && !domain.contains('@')
            && !address
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '"' | ',' | ';'))
    });
    if valid {
        Ok(address)
    } else {
        Err(AppError::invalid(
            "validation.address",
            format!("invalid address: {address:?}"),
        ))
    }
}

/// Split `local@domain` into its parts.
pub(crate) fn split_address(address: &str) -> AppResult<(String, String)> {
    let address = validate_address(address)?;
    let (local, domain) = address.split_once('@').expect("validated address has @");
    Ok((validate_local_part(local)?, domain.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_part_rules() {
        assert_eq!(validate_local_part(" A.Ivanov ").unwrap(), "a.ivanov");
        assert!(validate_local_part("shop_01-x").is_ok());
        for bad in ["", ".a", "a.", "a..b", "a+b", "иван", "a b"] {
            assert!(validate_local_part(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn address_rules() {
        assert_eq!(
            validate_address(" User@Example.COM ").unwrap(),
            "user@example.com"
        );
        for bad in [
            "user",
            "@example.com",
            "user@example",
            "a b@example.com",
            "a@b.c,d@e.f",
            "a@b@c.d",
        ] {
            assert!(validate_address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn addresses_include_aliases_of_any_domain() {
        let domains = Domains::from([("d1".into(), "x.org".into()), ("d2".into(), "y.org".into())]);
        let obj = json!({ "emailAddress": "A@x.org", "aliases": { "0": { "name": "B", "domainId": "d2" }, "1": { "name": "c", "domainId": "d1" } } });
        assert_eq!(
            addresses_of(&obj, &domains),
            vec!["a@x.org", "b@y.org", "c@x.org"]
        );
    }
}
