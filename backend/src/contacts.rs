//! Native contacts for the mail-user surface: Stalwart JMAP Contacts.
//!
//! Address books and `JSContact` 1.0 cards are read and written directly through the
//! caller's own account. `UserJmap` fixes the personal contacts account and
//! allowlists the methods used here, so no route can name another account.
//! Nothing is cached or persisted in the panel database.
//!
//! Wire contract, verified against Stalwart v0.16.24 (`af37a234981722493b74623a983581691d2b70b6`):
//! `AddressBook/get|set`, `ContactCard/get|query|set` under
//! `urn:ietf:params:jmap:contacts`; vCard import through `ContactCard/parse`.
//! Export uses native `CardDAV` discovery and UID queries, not a local serializer.

mod dav;
#[cfg(test)]
mod transfer_tests;
pub(crate) use dav::export;

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::ToSchema;

use crate::error::{AppError, AppResult};
use crate::jmap::{CONTACTS, UserJmap};

/// `JSContact` discriminator and version written on every card we create.
const CARD_TYPE: &str = "Card";
const CARD_VERSION: &str = "1.0";
/// `AddressBook/get` properties; the same list is returned to the UI.
const ADDRESS_BOOK_PROPERTIES: &[&str] = &[
    "id",
    "name",
    "description",
    "sortOrder",
    "isSubscribed",
    "isDefault",
];
/// Upper bound for one page of the contact list; aimed at a responsive user page.
const LIST_LIMIT: usize = 200;
/// Upper bound for autocomplete suggestions.
const SUGGEST_LIMIT: usize = 10;
/// Search scans at most this many native cards per request, never a partial index.
const SEARCH_CARD_LIMIT: usize = 10_000;
/// Also bound round trips if the native server returns unusually small pages.
const SEARCH_PAGE_LIMIT: usize = 100;
/// Decoded vCard file bound; one canonical source for the HTTP body cap too.
pub(crate) const MAX_IMPORT_BYTES: usize = 1024 * 1024;
/// Upper bound for the destination address-book id, validated before any native call.
pub(crate) const MAX_IMPORT_ADDRESS_BOOK_ID_BYTES: usize = 1024;
/// A decoded byte may expand to six JSON bytes in the worst case (`\uXXXX`).
const JSON_ESCAPE_BYTES_PER_INPUT: usize = 6;
/// Fixed room for the JSON object braces, field names and numeric metadata.
const IMPORT_REQUEST_ENVELOPE_BYTES: usize = 1024;
/// Worst-case JSON request body for a bounded import. Raises the route's body
/// limit for this endpoint only; the decoded 1 MiB limit is never changed.
pub(crate) const MAX_IMPORT_REQUEST_BYTES: usize = JSON_ESCAPE_BYTES_PER_INPUT
    * (MAX_IMPORT_BYTES + MAX_IMPORT_ADDRESS_BOOK_ID_BYTES)
    + IMPORT_REQUEST_ENVELOPE_BYTES;
const MAX_VALUES: usize = 50;

/// One page of the contact list plus the server-reported total.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ContactPage {
    pub(crate) items: Vec<ContactSummary>,
    /// Matches in the account for the same filter, not only the returned page.
    pub(crate) total: u64,
    /// Result position, which may be zero for an out-of-range empty native page.
    pub(crate) position: u32,
    /// Next result position; native listing advances by queried ids, search by matches.
    pub(crate) next_position: Option<u32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ContactSummary {
    pub(crate) id: String,
    pub(crate) full_name: String,
    pub(crate) organization: Option<String>,
    pub(crate) primary_email: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ContactSuggestion {
    pub(crate) id: String,
    pub(crate) full_name: String,
    pub(crate) email: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ContactDetail {
    pub(crate) id: String,
    pub(crate) uid: Option<String>,
    pub(crate) kind: Option<String>,
    pub(crate) full_name: String,
    pub(crate) given_name: Option<String>,
    pub(crate) surname: Option<String>,
    pub(crate) organization: Option<String>,
    pub(crate) emails: Vec<String>,
    pub(crate) phones: Vec<String>,
    pub(crate) notes: Option<String>,
    pub(crate) address_book_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub(crate) struct ContactInput {
    pub(crate) full_name: String,
    #[serde(default)]
    pub(crate) given_name: Option<String>,
    #[serde(default)]
    pub(crate) surname: Option<String>,
    #[serde(default)]
    pub(crate) organization: Option<String>,
    #[serde(default)]
    pub(crate) emails: Vec<String>,
    #[serde(default)]
    pub(crate) phones: Vec<String>,
    #[serde(default)]
    pub(crate) notes: Option<String>,
    pub(crate) address_book_ids: Vec<String>,
    /// A stable UID; generated server-side when absent. Never changed on update.
    #[serde(default)]
    pub(crate) uid: Option<String>,
}

/// Import acknowledgement. Failed indices are zero-based file order; writes are never retried.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ContactImportResult {
    pub(crate) created: Vec<ContactDetail>,
    pub(crate) failed: Vec<ContactImportFailure>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ContactImportFailure {
    pub(crate) index: usize,
    pub(crate) code: String,
    pub(crate) message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct AddressBookView {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) sort_order: i64,
    pub(crate) is_subscribed: bool,
    pub(crate) is_default: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct AddressBookInput {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) description: Option<String>,
    #[serde(default)]
    pub(crate) sort_order: Option<i64>,
    #[serde(default)]
    pub(crate) is_subscribed: Option<bool>,
}

/* Address books */

pub(crate) async fn address_books(jmap: &UserJmap) -> AppResult<Vec<AddressBookView>> {
    let result = jmap
        .call(
            CONTACTS,
            "AddressBook/get",
            json!({"properties": ADDRESS_BOOK_PROPERTIES}),
        )
        .await?;
    let mut out: Vec<AddressBookView> = result["list"]
        .as_array()
        .map(|list| list.iter().map(address_book_view).collect())
        .unwrap_or_default();
    out.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(out)
}

pub(crate) async fn get_address_book(jmap: &UserJmap, id: &str) -> AppResult<AddressBookView> {
    let result = jmap
        .call(
            CONTACTS,
            "AddressBook/get",
            json!({"ids": [id], "properties": ADDRESS_BOOK_PROPERTIES}),
        )
        .await?;
    result["list"]
        .as_array()
        .filter(|list| list.len() == 1)
        .and_then(|list| list.first())
        .filter(|book| book["id"] == id)
        .map(address_book_view)
        .ok_or(AppError::NotFound("address book"))
}

pub(crate) async fn create_address_book(
    jmap: &UserJmap,
    input: &AddressBookInput,
) -> AppResult<AddressBookView> {
    let name = validate_address_book_name(&input.name)?;
    let mut object = Map::new();
    object.insert("name".into(), json!(name));
    if let Some(description) = non_empty(input.description.as_deref()) {
        object.insert("description".into(), json!(description));
    }
    if let Some(sort_order) = input.sort_order {
        object.insert("sortOrder".into(), json!(sort_order));
    }
    if let Some(is_subscribed) = input.is_subscribed {
        object.insert("isSubscribed".into(), json!(is_subscribed));
    }
    let result = jmap
        .call(
            CONTACTS,
            "AddressBook/set",
            json!({"create": {"new": Value::Object(object)}}),
        )
        .await?;
    if let Some(error) = address_book_error(&result) {
        return Err(error);
    }
    let id = result["created"]["new"]["id"]
        .as_str()
        .ok_or_else(|| AppError::upstream("address book create response is missing the id"))?;
    get_address_book(jmap, id).await
}

pub(crate) async fn update_address_book(
    jmap: &UserJmap,
    id: &str,
    input: &AddressBookInput,
) -> AppResult<AddressBookView> {
    let name = validate_address_book_name(&input.name)?;
    let mut patch = Map::new();
    patch.insert("name".into(), json!(name));
    // `null` is the native way to clear a description (`addressbook/set.rs`).
    patch.insert(
        "description".into(),
        non_empty(input.description.as_deref())
            .map_or(Value::Null, |description| json!(description)),
    );
    if let Some(sort_order) = input.sort_order {
        patch.insert("sortOrder".into(), json!(sort_order));
    }
    if let Some(is_subscribed) = input.is_subscribed {
        patch.insert("isSubscribed".into(), json!(is_subscribed));
    }
    let result = jmap
        .call(
            CONTACTS,
            "AddressBook/set",
            json!({"update": {id: Value::Object(patch)}}),
        )
        .await?;
    if let Some(error) = address_book_error(&result) {
        return Err(error);
    }
    get_address_book(jmap, id).await
}

/// Delete an address book and, with `remove_contents`, the cards it holds.
pub(crate) async fn delete_address_book(
    jmap: &UserJmap,
    id: &str,
    remove_contents: bool,
) -> AppResult<()> {
    let args = if remove_contents {
        json!({"destroy": [id], "onDestroyRemoveContents": true})
    } else {
        json!({"destroy": [id]})
    };
    let result = jmap.call(CONTACTS, "AddressBook/set", args).await?;
    address_book_error(&result).map_or(Ok(()), Err)
}

/* Cards */

pub(crate) async fn list(
    jmap: &UserJmap,
    query: Option<&str>,
    address_book: Option<&str>,
    position: i64,
) -> AppResult<ContactPage> {
    let args = list_arguments(address_book, position)?;
    if let Some(query) = query.and_then(trimmed) {
        let cards = search_cards(jmap, query, address_book).await?;
        return search_page(&cards, position);
    }
    let result = jmap.call(CONTACTS, "ContactCard/query", args).await?;
    let ids: Vec<String> = result["ids"]
        .as_array()
        .ok_or_else(|| AppError::upstream("contact query ids are missing"))?
        .iter()
        .map(|id| {
            id.as_str()
                .map(str::to_owned)
                .ok_or_else(|| AppError::upstream("invalid contact query id"))
        })
        .collect::<AppResult<_>>()?;
    if ids.len() > LIST_LIMIT {
        return Err(AppError::upstream("contact query exceeds the page limit"));
    }
    let cards = if ids.is_empty() {
        Vec::new()
    } else {
        get_cards(jmap, &ids).await?
    };
    contact_page(&result, &ids, &cards)
}

fn contact_position(position: i64) -> AppResult<u32> {
    let position = i32::try_from(position)
        .ok()
        .filter(|position| *position >= 0)
        .ok_or_else(|| {
            AppError::invalid(
                "contact.position_invalid",
                "Contact position must be between 0 and 2147483647",
            )
        })?;
    Ok(position.cast_unsigned())
}

fn list_arguments(address_book: Option<&str>, position: i64) -> AppResult<Value> {
    let position = contact_position(position)?;
    let mut args = Map::new();
    args.insert("limit".into(), json!(LIST_LIMIT));
    args.insert("position".into(), json!(position));
    args.insert("calculateTotal".into(), json!(true));
    // Use native document order: the pinned server's explicit created sort can
    // produce an empty unfiltered query even when ContactCard/get returns cards.
    if let Some(address_book) = address_book.and_then(trimmed) {
        args.insert("filter".into(), json!({"inAddressBook":address_book}));
    }
    Ok(Value::Object(args))
}

fn search_page(cards: &[Value], position: i64) -> AppResult<ContactPage> {
    let position = contact_position(position)?;
    let total = cards.len() as u64;
    let items: Vec<_> = cards
        .iter()
        .skip(
            usize::try_from(position)
                .map_err(|_| AppError::upstream("invalid contact position"))?,
        )
        .take(LIST_LIMIT)
        .map(card_summary)
        .collect();
    let consumed = u64::from(position) + items.len() as u64;
    let next_position = if consumed < total {
        Some(u32::try_from(consumed).map_err(|_| AppError::upstream("invalid contact position"))?)
    } else {
        None
    };
    Ok(ContactPage {
        items,
        total,
        position,
        next_position,
    })
}

fn contact_page(result: &Value, ids: &[String], cards: &[Value]) -> AppResult<ContactPage> {
    let position = result["position"]
        .as_u64()
        .and_then(|position| u32::try_from(position).ok())
        .filter(|position| *position <= i32::MAX.cast_unsigned())
        .ok_or_else(|| AppError::upstream("invalid contact query position"))?;
    let total = result["total"]
        .as_u64()
        .ok_or_else(|| AppError::upstream("contact query total is missing"))?;
    let consumed = u64::from(position) + ids.len() as u64;
    let next_position = if !ids.is_empty() && consumed < total {
        Some(
            u32::try_from(consumed)
                .ok()
                .filter(|position| *position <= i32::MAX.cast_unsigned())
                .ok_or_else(|| {
                    AppError::upstream("contact query position exceeds the supported range")
                })?,
        )
    } else {
        None
    };
    let cards: HashMap<&str, &Value> = cards
        .iter()
        .filter_map(|card| card["id"].as_str().map(|id| (id, card)))
        .collect();
    let items = ids
        .iter()
        .filter_map(|id| cards.get(id.as_str()).map(|card| card_summary(card)))
        .collect();
    Ok(ContactPage {
        items,
        total,
        position,
        next_position,
    })
}

pub(crate) async fn autocomplete(
    jmap: &UserJmap,
    query: &str,
) -> AppResult<Vec<ContactSuggestion>> {
    let Some(query) = trimmed(query) else {
        return Ok(Vec::new());
    };
    let cards = search_cards(jmap, query, None).await?;
    let out: Vec<ContactSuggestion> = cards
        .iter()
        .take(SUGGEST_LIMIT)
        .map(|card| {
            let detail = card_detail(card);
            ContactSuggestion {
                id: detail.id,
                full_name: detail.full_name,
                email: detail.emails.into_iter().next(),
            }
        })
        .collect();
    Ok(out)
}

/// Search the caller's current native cards, not Stalwart's text index (which
/// does not index FN). Every whitespace-separated, lowercased word must be a
/// substring of a displayed name, organization, email or phone. List search and
/// suggestions share this contract and full-name/ID ordering. No results survive
/// the request. Oversized or changing native snapshots fail rather than truncate.
async fn search_cards(
    jmap: &UserJmap,
    query: &str,
    address_book: Option<&str>,
) -> AppResult<Vec<Value>> {
    let mut snapshot = SearchSnapshot::default();
    let mut matches = Vec::new();
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut pages = 0;
    loop {
        if pages == SEARCH_PAGE_LIMIT {
            return Err(AppError::upstream(
                "contact search exceeds the 100-page limit",
            ));
        }
        pages += 1;
        let position = snapshot.ids.len();
        let args = list_arguments(
            address_book,
            i64::try_from(position)
                .map_err(|_| AppError::upstream("contact search position is out of range"))?,
        )?;
        let result = jmap.call(CONTACTS, "ContactCard/query", args).await?;
        let ids = snapshot.page(&result)?;
        if !ids.is_empty() {
            let result = jmap
                .call(
                    CONTACTS,
                    "ContactCard/get",
                    json!({"ids": ids,
                    "properties": ["id", "name", "emails", "phones", "organizations"]}),
                )
                .await?;
            for card in snapshot.cards(&result, &ids)? {
                if card_matches(&card, &words) {
                    matches.push(card);
                }
            }
        }
        if snapshot.ids.len() == snapshot.total.unwrap_or_default() {
            break;
        }
    }
    // Covers changes after the last query and during hydration, including a
    // one-page search. Never retry a changing snapshot or return partial totals.
    let final_query = jmap
        .call(
            CONTACTS,
            "ContactCard/query",
            list_arguments(address_book, 0)?,
        )
        .await?;
    snapshot.validate_query(&final_query)?;
    matches.sort_by_cached_key(|card| {
        let detail = card_detail(card);
        (detail.full_name.to_lowercase(), detail.id)
    });
    Ok(matches)
}

#[derive(Default)]
struct SearchSnapshot {
    ids: BTreeSet<String>,
    total: Option<usize>,
    query_state: Option<String>,
    card_state: Option<String>,
}

impl SearchSnapshot {
    fn validate_query(&self, result: &Value) -> AppResult<(usize, String)> {
        let total = result["total"]
            .as_u64()
            .and_then(|total| usize::try_from(total).ok())
            .filter(|total| *total <= SEARCH_CARD_LIMIT)
            .ok_or_else(|| {
                AppError::upstream(
                    "contact search total is missing or exceeds the 10000-card limit",
                )
            })?;
        let state = result["queryState"]
            .as_str()
            .filter(|state| !state.is_empty())
            .ok_or_else(|| AppError::upstream("contact search query state is missing"))?;
        if self.total.is_some_and(|expected| expected != total)
            || self
                .query_state
                .as_deref()
                .is_some_and(|expected| expected != state)
        {
            return Err(AppError::upstream("contacts changed during search"));
        }
        Ok((total, state.to_owned()))
    }

    fn page(&mut self, result: &Value) -> AppResult<Vec<String>> {
        let (total, state) = self.validate_query(result)?;
        if result["position"].as_u64() != Some(self.ids.len() as u64) {
            return Err(AppError::upstream(
                "contact search query position did not advance",
            ));
        }
        let ids = result["ids"]
            .as_array()
            .ok_or_else(|| AppError::upstream("contact search ids are missing"))?;
        if ids.len() > LIST_LIMIT
            || self.ids.len() + ids.len() > total
            || (ids.is_empty() && self.ids.len() < total)
        {
            return Err(AppError::upstream(
                "contact search query page is incomplete or oversized",
            ));
        }
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let id = id
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| AppError::upstream("invalid contact search id"))?;
            if !self.ids.insert(id.to_owned()) {
                return Err(AppError::upstream("contact search query repeated an id"));
            }
            out.push(id.to_owned());
        }
        self.total = Some(total);
        self.query_state = Some(state);
        Ok(out)
    }

    fn cards(&mut self, result: &Value, ids: &[String]) -> AppResult<Vec<Value>> {
        let state = result["state"]
            .as_str()
            .filter(|state| !state.is_empty())
            .ok_or_else(|| AppError::upstream("contact search card state is missing"))?;
        if self
            .card_state
            .as_deref()
            .is_some_and(|expected| expected != state)
        {
            return Err(AppError::upstream("contacts changed during search"));
        }
        let cards = result["list"]
            .as_array()
            .ok_or_else(|| AppError::upstream("contact search cards are missing"))?;
        let expected: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
        let mut actual = BTreeSet::new();
        for card in cards {
            let id = card["id"]
                .as_str()
                .ok_or_else(|| AppError::upstream("contact search card id is missing"))?;
            if !actual.insert(id) || !expected.contains(id) {
                return Err(AppError::upstream(
                    "contact search returned duplicate or unexpected cards",
                ));
            }
        }
        if actual != expected
            || result["notFound"]
                .as_array()
                .is_none_or(|ids| !ids.is_empty())
        {
            return Err(AppError::upstream("contact search hydration is incomplete"));
        }
        self.card_state = Some(state.to_owned());
        Ok(cards.clone())
    }
}

fn card_matches(card: &Value, words: &[String]) -> bool {
    let detail = card_detail(card);
    let mut fields = vec![detail.full_name];
    fields.extend(detail.given_name);
    fields.extend(detail.surname);
    fields.extend(detail.organization);
    fields.extend(detail.emails);
    fields.extend(detail.phones);
    let fields: Vec<String> = fields
        .into_iter()
        .map(|field| field.to_lowercase())
        .collect();
    words
        .iter()
        .all(|word| fields.iter().any(|field| field.contains(word)))
}

pub(crate) async fn get(jmap: &UserJmap, id: &str) -> AppResult<ContactDetail> {
    let result = jmap
        .call(CONTACTS, "ContactCard/get", json!({"ids": [id]}))
        .await?;
    result["list"]
        .as_array()
        .and_then(|list| list.first())
        .map(card_detail)
        .ok_or(AppError::NotFound("contact"))
}

pub(crate) async fn create(jmap: &UserJmap, input: &ContactInput) -> AppResult<ContactDetail> {
    let card = create_card_from_input(input)?;
    let uid = card["uid"]
        .as_str()
        .ok_or_else(create_uncertain)?
        .to_owned();
    let result = jmap
        .call(
            CONTACTS,
            "ContactCard/set",
            json!({"create": {"new": card}}),
        )
        .await?;
    if let Some(error) = contact_error(&result) {
        if result["created"]
            .as_object()
            .is_some_and(|created| !created.is_empty())
        {
            return Err(create_uncertain());
        }
        return Err(error);
    }
    if result.get("notCreated").is_some_and(|errors| {
        !errors.is_null() && errors.as_object().is_none_or(|errors| !errors.is_empty())
    }) {
        return Err(create_uncertain());
    }
    let created = result["created"]
        .as_object()
        .filter(|created| created.len() == 1)
        .ok_or_else(create_uncertain)?;
    let id = created.get("new").ok_or_else(create_uncertain)?["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(create_uncertain)?;
    let readback = jmap
        .call(CONTACTS, "ContactCard/get", json!({"ids": [id]}))
        .await
        .map_err(|_| create_uncertain())?;
    if readback
        .get("notFound")
        .is_some_and(|ids| ids.as_array().is_none_or(|ids| !ids.is_empty()))
    {
        return Err(create_uncertain());
    }
    let saved = readback["list"]
        .as_array()
        .filter(|cards| cards.len() == 1)
        .and_then(|cards| cards.first())
        .filter(|card| card["id"] == id && card["uid"] == uid)
        .ok_or_else(create_uncertain)?;
    Ok(card_detail(saved))
}

fn create_uncertain() -> AppError {
    AppError::upstream("Contact creation was not confirmed; refresh contacts before retrying")
}

pub(crate) async fn update(
    jmap: &UserJmap,
    id: &str,
    input: &ContactInput,
) -> AppResult<ContactDetail> {
    // Fetch the caller's current card first: every represented field is rebuilt from
    // it, so native details the form cannot show survive the edit.
    let (existing, state) = get_card(jmap, id).await?;
    let patch = update_card_from_input(&existing, input)?;
    let mut args = json!({"update": {id: patch}});
    // Native `ifInState`: a concurrent change is rejected rather than patched from a
    // stale copy of the card.
    if let Some(state) = state {
        args["ifInState"] = json!(state);
    }
    let result = jmap.call(CONTACTS, "ContactCard/set", args).await?;
    if let Some(error) = contact_error(&result) {
        return Err(error);
    }
    get(jmap, id).await
}

pub(crate) async fn delete(jmap: &UserJmap, id: &str) -> AppResult<()> {
    let result = jmap
        .call(CONTACTS, "ContactCard/set", json!({"destroy": [id]}))
        .await?;
    contact_error(&result).map_or(Ok(()), Err)
}

/// Frame a file only; all property decoding remains with native ContactCard/parse.
fn import_frames(content: &str) -> Option<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    let mut current = None;
    for line in content.split_inclusive('\n') {
        let boundary = line.trim_end_matches(['\r', '\n']);
        if boundary.eq_ignore_ascii_case("BEGIN:VCARD") {
            if current.is_some() {
                return None;
            }
            current = Some(Vec::new());
        }
        if let Some(bytes) = &mut current {
            bytes.extend_from_slice(line.as_bytes());
            if boundary.eq_ignore_ascii_case("END:VCARD") {
                frames.push(current.take()?);
            }
        } else if !boundary.trim().is_empty() {
            return None;
        }
    }
    (current.is_none() && !frames.is_empty()).then_some(frames)
}

fn import_invalid() -> AppError {
    AppError::invalid(
        "contact.import_invalid",
        "The file contains an invalid vCard",
    )
}

pub(super) async fn parse_vcard(jmap: &UserJmap, content: Vec<u8>) -> AppResult<Value> {
    let uploaded = jmap.upload(CONTACTS, content, "text/vcard").await?;
    let blob_id = uploaded["blobId"]
        .as_str()
        .ok_or_else(|| AppError::upstream("vCard upload acknowledgement is missing"))?;
    let result = jmap
        .call(CONTACTS, "ContactCard/parse", json!({"blobIds":[blob_id]}))
        .await?;
    for field in ["notParsable", "notFound"] {
        if !result[field].is_null() && !result[field].is_array() {
            return Err(AppError::upstream(
                "vCard parse acknowledgement is malformed",
            ));
        }
        if result[field]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        {
            return Err(import_invalid());
        }
    }
    let parsed = result["parsed"]
        .as_object()
        .filter(|items| items.len() == 1)
        .ok_or_else(import_invalid)?;
    parsed
        .get(blob_id)
        .filter(|card| card.is_object())
        .cloned()
        .ok_or_else(import_invalid)
}

/// Preserve native contact metadata; reject transport/server fields and patch injection.
fn import_card(card: &Value, address_book_id: &str) -> AppResult<Value> {
    let mut object = card.as_object().cloned().ok_or_else(import_invalid)?;
    // Native `created`/`updated` encode vCard CREATED/REV, not server ownership fields.
    if object.keys().any(|key| {
        key.starts_with('#')
            || key.contains('/')
            || matches!(
                key.as_str(),
                "id" | "accountId"
                    | "addressBookIds"
                    | "blobId"
                    | "href"
                    | "properties"
                    | "isFlagged"
            )
    }) || object.get("@type").and_then(Value::as_str) != Some(CARD_TYPE)
        || object.get("version").and_then(Value::as_str) != Some(CARD_VERSION)
    {
        return Err(import_invalid());
    }
    object.insert("addressBookIds".into(), json!({address_book_id:true}));
    Ok(Value::Object(object))
}

fn import_failure(index: usize, code: &str, message: &str) -> ContactImportFailure {
    ContactImportFailure {
        index,
        code: code.to_owned(),
        message: message.to_owned(),
    }
}

pub(crate) async fn import(
    jmap: &UserJmap,
    content: Vec<u8>,
    address_book_id: &str,
) -> AppResult<ContactImportResult> {
    if content.is_empty() {
        return Err(AppError::invalid(
            "contact.import_empty",
            "The file is empty",
        ));
    }
    if content.len() > MAX_IMPORT_BYTES {
        return Err(AppError::invalid(
            "contact.import_too_large",
            "The vCard file exceeds 1 MiB",
        ));
    }
    // Validate the destination id before any native lookup so an empty or
    // oversized value never reaches Stalwart.
    if address_book_id.is_empty() || address_book_id.len() > MAX_IMPORT_ADDRESS_BOOK_ID_BYTES {
        return Err(AppError::invalid(
            "contact.invalid",
            "The destination address book id is invalid",
        ));
    }
    // Fixed personal account is the sole ownership boundary; no shared-account selector.
    let book = get_address_book(jmap, address_book_id).await?;
    if book.id != address_book_id {
        return Err(AppError::Forbidden);
    }
    let text = std::str::from_utf8(&content).map_err(|_| import_invalid())?;
    let Some(frames) = import_frames(text) else {
        // Native parser decides the parse error; framing additionally rejects ignored trailing data.
        parse_vcard(jmap, content).await?;
        return Err(import_invalid());
    };
    if frames.len() > 100 {
        return Err(AppError::invalid(
            "contact.import_too_many",
            "Import at most 100 contacts",
        ));
    }
    let mut out = ContactImportResult {
        created: Vec::new(),
        failed: Vec::new(),
    };
    let mut create = Map::new();
    let mut uids = BTreeSet::new();
    for (index, bytes) in frames.into_iter().enumerate() {
        match parse_vcard(jmap, bytes)
            .await
            .and_then(|card| import_card(&card, address_book_id))
        {
            Ok(card) => {
                if card["uid"]
                    .as_str()
                    .is_some_and(|uid| !uids.insert(uid.to_owned()))
                {
                    out.failed.push(import_failure(
                        index,
                        "contact.uid_exists",
                        "The file repeats a contact UID",
                    ));
                } else {
                    create.insert(index.to_string(), card);
                }
            }
            Err(error) => out
                .failed
                .push(import_failure(index, error.code(), &error.to_string())),
        }
    }
    if create.is_empty() {
        return Ok(out);
    }
    let mut indices: Vec<usize> = create
        .keys()
        .map(|key| key.parse().expect("generated index"))
        .collect();
    indices.sort_unstable();
    let Ok(result) = jmap
        .call(CONTACTS, "ContactCard/set", json!({"create":create}))
        .await
    else {
        out.failed.extend(indices.into_iter().map(|index| {
            import_failure(
                index,
                "contact.import_uncertain",
                "Import outcome is unknown; refresh contacts before retrying",
            )
        }));
        return Ok(out);
    };
    import_ack(jmap, &result, &indices, &create, &mut out).await;
    out.failed.sort_by_key(|failure| failure.index);
    Ok(out)
}

async fn import_ack(
    jmap: &UserJmap,
    result: &Value,
    indices: &[usize],
    inputs: &Map<String, Value>,
    out: &mut ContactImportResult,
) {
    let expected: BTreeSet<String> = indices.iter().map(ToString::to_string).collect();
    let mut seen = BTreeSet::new();
    let mut acknowledged_ids = BTreeSet::new();
    let valid = ["created", "notCreated"].into_iter().all(|field| {
        result[field].is_null()
            || result[field].as_object().is_some_and(|items| {
                items
                    .keys()
                    .all(|key| expected.contains(key) && seen.insert(key.clone()))
            })
    });
    let unique_ids = result["created"].is_null()
        || result["created"].as_object().is_some_and(|created| {
            created.values().all(|card| {
                card["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .is_some_and(|id| acknowledged_ids.insert(id))
            })
        });
    if !valid || !unique_ids || seen != expected {
        out.failed.extend(indices.iter().map(|index| {
            import_failure(
                *index,
                "contact.import_uncertain",
                "Import acknowledgement is incomplete; refresh contacts before retrying",
            )
        }));
        return;
    }
    for index in indices {
        let key = index.to_string();
        let failure = &result["notCreated"][&key];
        if !failure.is_null() {
            let code = match failure["type"].as_str() {
                Some("overQuota") => "contact.quota_exceeded",
                Some("forbidden") => "auth.forbidden",
                Some("invalidProperties")
                    if failure["properties"]
                        .as_array()
                        .is_some_and(|properties| properties == &[json!("uid")]) =>
                {
                    "contact.uid_exists"
                }
                Some("invalidProperties") => "contact.import_invalid",
                _ => "contact.rejected",
            };
            out.failed.push(import_failure(
                *index,
                code,
                "Native server rejected this contact",
            ));
            continue;
        }
        let Some(id) = result["created"][&key]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
        else {
            out.failed.push(import_failure(
                *index,
                "contact.import_uncertain",
                "Contact creation acknowledgement is missing",
            ));
            continue;
        };
        match get_card(jmap, id).await {
            Ok((card, _))
                if card["id"] == id
                    && card["addressBookIds"] == inputs[&key]["addressBookIds"]
                    && (inputs[&key]["uid"].is_null() || card["uid"] == inputs[&key]["uid"]) =>
            {
                out.created.push(card_detail(&card));
            }
            _ => out.failed.push(import_failure(
                *index,
                "contact.import_uncertain",
                "Contact was created but readback failed; refresh before retrying",
            )),
        }
    }
}

/* JMAP helpers */

async fn get_cards(jmap: &UserJmap, ids: &[String]) -> AppResult<Vec<Value>> {
    let result = jmap
        .call(CONTACTS, "ContactCard/get", json!({"ids": ids}))
        .await?;
    Ok(result["list"].as_array().cloned().unwrap_or_default())
}

/// Fetch one card of the caller's own account as the raw native `JSContact` object,
/// together with the collection state for a guarded read-modify-write.
async fn get_card(jmap: &UserJmap, id: &str) -> AppResult<(Value, Option<String>)> {
    let result = jmap
        .call(CONTACTS, "ContactCard/get", json!({"ids": [id]}))
        .await?;
    let card = result["list"]
        .as_array()
        .filter(|list| list.len() == 1)
        .and_then(|list| list.first())
        .filter(|card| card["id"] == id)
        .cloned()
        .ok_or(AppError::NotFound("contact"))?;
    Ok((card, result["state"].as_str().map(str::to_owned)))
}

fn address_book_view(value: &Value) -> AddressBookView {
    AddressBookView {
        id: value["id"].as_str().unwrap_or_default().to_owned(),
        name: value["name"].as_str().unwrap_or_default().to_owned(),
        description: value["description"].as_str().map(str::to_owned),
        sort_order: value["sortOrder"].as_i64().unwrap_or(0),
        is_subscribed: value["isSubscribed"].as_bool().unwrap_or(true),
        is_default: value["isDefault"].as_bool().unwrap_or(false),
    }
}

fn card_summary(value: &Value) -> ContactSummary {
    let detail = card_detail(value);
    ContactSummary {
        id: detail.id,
        full_name: detail.full_name,
        organization: detail.organization,
        primary_email: detail.emails.into_iter().next(),
    }
}

fn card_detail(value: &Value) -> ContactDetail {
    let name = &value["name"];
    let components = name["components"].as_array().cloned().unwrap_or_default();
    let component = |kind: &str| {
        components.iter().find_map(|item| {
            (item["kind"].as_str() == Some(kind))
                .then(|| item["value"].as_str())
                .flatten()
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
    };
    let given_name = component("given");
    let surname = component("surname");
    let full_name = name["full"]
        .as_str()
        .filter(|value| !value.is_empty())
        .map_or_else(
            || {
                [given_name.as_deref(), surname.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ")
            },
            str::to_owned,
        );
    ContactDetail {
        id: value["id"].as_str().unwrap_or_default().to_owned(),
        uid: value["uid"].as_str().map(str::to_owned),
        kind: value["kind"].as_str().map(str::to_owned),
        full_name,
        given_name,
        surname,
        organization: first_named(value, "organizations", "name"),
        emails: named_values(value, "emails", "address"),
        phones: named_values(value, "phones", "number"),
        notes: first_named(value, "notes", "note"),
        address_book_ids: map_keys(value, "addressBookIds"),
    }
}

fn first_named(value: &Value, collection: &str, field: &str) -> Option<String> {
    value[collection]
        .as_object()
        .and_then(|items| items.values().find_map(|item| item[field].as_str()))
        .map(str::to_owned)
}

fn named_values(value: &Value, collection: &str, field: &str) -> Vec<String> {
    value[collection]
        .as_object()
        .map(|items| {
            let mut values: Vec<String> = items
                .values()
                .filter_map(|item| item[field].as_str())
                .map(str::to_owned)
                .collect();
            values.sort();
            values
        })
        .unwrap_or_default()
}

fn map_keys(value: &Value, field: &str) -> Vec<String> {
    value[field]
        .as_object()
        .map(|items| {
            let mut keys: Vec<String> = items.keys().cloned().collect();
            keys.sort();
            keys
        })
        .unwrap_or_default()
}

/// Build a create with its stable UID before dispatch. Empty organization and note
/// collections stay omitted; update and import never call this generator.
fn create_card_from_input(input: &ContactInput) -> AppResult<Value> {
    let full_name = validate_contact(input)?;
    let mut card = Map::new();
    card.insert("@type".into(), json!(CARD_TYPE));
    card.insert("version".into(), json!(CARD_VERSION));
    card.insert("kind".into(), json!("individual"));
    let uid = non_empty(input.uid.as_deref()).map_or_else(
        || {
            sqlx::types::uuid::Builder::from_random_bytes(rand::random())
                .into_uuid()
                .urn()
                .to_string()
        },
        str::to_owned,
    );
    card.insert("uid".into(), json!(uid));
    card.insert("name".into(), name_from_input(full_name, input));
    if let Some(organization) = non_empty(input.organization.as_deref()) {
        card.insert(
            "organizations".into(),
            singleton_collection(organization, "name"),
        );
    }
    card.insert(
        "emails".into(),
        json!(indexed(input.emails.iter(), "address")),
    );
    card.insert(
        "phones".into(),
        json!(indexed(input.phones.iter(), "number")),
    );
    if let Some(notes) = non_empty(input.notes.as_deref()) {
        card.insert("notes".into(), singleton_collection(notes, "note"));
    }
    card.insert(
        "addressBookIds".into(),
        address_books_object(&input.address_book_ids),
    );
    Ok(Value::Object(card))
}

/// Build a `ContactCard/set` patch that changes only what the form represents.
///
/// Each represented property is rebuilt from `existing`, so native details the form
/// cannot show survive an edit: every `name` component (title, credential, extra
/// given/surname parts, phonetic data) and the other `name` fields, the stable entry
/// ids and metadata of `emails`/`phones` (contexts, preferences, product ids), extra
/// `organizations` and `notes` entries, and any unrepresented top-level property
/// (nicknames, keywords, members, links, …) that is simply not sent. `uid`, `kind`,
/// `@type` and `version` are never patched.
fn update_card_from_input(existing: &Value, input: &ContactInput) -> AppResult<Value> {
    let full_name = validate_contact(input)?;
    let mut patch = Map::new();
    patch.insert(
        "name".into(),
        merged_name(&existing["name"], full_name, input),
    );
    patch.insert(
        "emails".into(),
        merged_collection(&existing["emails"], &input.emails, "address")?,
    );
    patch.insert(
        "phones".into(),
        merged_collection(&existing["phones"], &input.phones, "number")?,
    );
    patch.insert(
        "addressBookIds".into(),
        address_books_object(&input.address_book_ids),
    );
    // Only the organization/note the form shows is touched, through the native
    // JSON-pointer patches the v0.16.24 tests exercise (`nicknames/k1: null` deletes,
    // `.../<id>/<field>` sets). Every other entry and field survives.
    for (key, value) in singleton_patches(
        &existing["organizations"],
        input.organization.as_deref(),
        "name",
        "organizations",
    ) {
        patch.insert(key, value);
    }
    for (key, value) in
        singleton_patches(&existing["notes"], input.notes.as_deref(), "note", "notes")
    {
        patch.insert(key, value);
    }
    Ok(Value::Object(patch))
}

/// A fresh `name` object from the form (create path).
fn name_from_input(full_name: &str, input: &ContactInput) -> Value {
    let mut name = Map::new();
    name.insert("full".into(), json!(full_name));
    let mut components = Vec::new();
    for (kind, value) in [("given", &input.given_name), ("surname", &input.surname)] {
        if let Some(value) = non_empty(value.as_deref()) {
            components.push(json!({"kind": kind, "value": value}));
        }
    }
    if !components.is_empty() {
        name.insert("components".into(), Value::Array(components));
    }
    Value::Object(name)
}

/// Merge the form's full/given/surname into an existing `name`, preserving every
/// other component (title, credential, extra same-kind components, phonetic data)
/// and every other field.
///
/// `card_detail` projects the *first* component of a kind, so only that first
/// `given`/`surname` component is changed or cleared. Additional components of the
/// same kind (e.g. a middle name stored as a second `given`) are never touched.
fn merged_name(existing: &Value, full_name: &str, input: &ContactInput) -> Value {
    let mut name = existing.as_object().cloned().unwrap_or_default();
    name.insert("full".into(), json!(full_name));
    let components: Vec<Value> = name
        .remove("components")
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut seen_given = false;
    let mut seen_surname = false;
    let mut merged = Vec::with_capacity(components.len() + 2);
    for mut component in components {
        let kind = component["kind"].as_str().unwrap_or_default().to_owned();
        let mut dropped = false;
        match kind.as_str() {
            "given" if !seen_given => {
                seen_given = true;
                match non_empty(input.given_name.as_deref()) {
                    Some(value) => component["value"] = json!(value),
                    None => dropped = true,
                }
            }
            "surname" if !seen_surname => {
                seen_surname = true;
                match non_empty(input.surname.as_deref()) {
                    Some(value) => component["value"] = json!(value),
                    None => dropped = true,
                }
            }
            _ => {}
        }
        if !dropped {
            merged.push(component);
        }
    }
    if !seen_given && let Some(value) = non_empty(input.given_name.as_deref()) {
        merged.push(json!({"kind": "given", "value": value}));
    }
    if !seen_surname && let Some(value) = non_empty(input.surname.as_deref()) {
        merged.push(json!({"kind": "surname", "value": value}));
    }
    if !merged.is_empty() {
        name.insert("components".into(), Value::Array(merged));
    }
    Value::Object(name)
}

/// Merge the form's values into an existing collection while keeping the stable entry
/// id and all metadata (contexts, preferences, product ids) of every native entry.
///
/// Values still present are matched to their own entry and kept unchanged. A pure
/// addition (no leftover native entry) gets fresh ids; a pure deletion drops the
/// leftover entries. A single leftover native entry and a single leftover supplied
/// value is the only replacement that is unambiguous, so it edits that entry in place
/// keeping its id and metadata. A larger replacement would have to map the sorted
/// display order onto the native map order and is rejected rather than guessed.
fn merged_collection(existing: &Value, values: &[String], field: &str) -> AppResult<Value> {
    let entries: Vec<(String, Value)> = existing
        .as_object()
        .map(|items| {
            items
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default();
    let same = |left: &str, right: &str| {
        if field == "address" {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    };

    let mut consumed = vec![false; entries.len()];
    let mut kept: Vec<(String, Value)> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    for value in values {
        let wanted = value.trim();
        let mut matched: Option<usize> = None;
        for (index, (_, entry)) in entries.iter().enumerate() {
            if consumed[index] {
                continue;
            }
            if entry
                .get(field)
                .and_then(Value::as_str)
                .is_some_and(|existing_value| same(existing_value, wanted))
            {
                matched = Some(index);
                break;
            }
        }
        match matched {
            Some(index) => {
                consumed[index] = true;
                let (key, entry) = &entries[index];
                kept.push((key.clone(), entry.clone()));
            }
            None => pending.push(wanted.to_owned()),
        }
    }

    let remaining: Vec<usize> = (0..entries.len())
        .filter(|index| !consumed[*index])
        .collect();
    match (pending.len(), remaining.len()) {
        // Every remaining native entry was removed by the form.
        (0, _) => {}
        // Every remaining supplied value is new; a fresh id is the only safe choice.
        (_, 0) => {
            let mut used: BTreeSet<String> = entries.iter().map(|(key, _)| key.clone()).collect();
            used.extend(kept.iter().map(|(key, _)| key.clone()));
            let mut counter = 0usize;
            for value in pending {
                let key = loop {
                    counter += 1;
                    let candidate = format!("k{counter}");
                    if !used.contains(&candidate) {
                        break candidate;
                    }
                };
                used.insert(key.clone());
                kept.push((key, entry_with(field, &value)));
            }
        }
        // Exactly one replacement: the only leftover native entry and the only
        // leftover supplied value must be each other, so its id and metadata are kept.
        (1, 1) => {
            let index = remaining[0];
            let value = pending.pop().expect("one leftover supplied value");
            let (key, mut entry) = entries[index].clone();
            entry[field] = json!(value);
            kept.push((key, entry));
        }
        _ => {
            return Err(AppError::conflict(
                "contact.edit_unsupported",
                "This change cannot be applied without guessing which native entry it edits.",
            ));
        }
    }
    Ok(Value::Object(kept.into_iter().collect()))
}

/// Patch keys for the single organization/note the form shows.
///
/// Returns an empty list when the form value equals the native one, so the property
/// is left untouched. Otherwise only the shown entry is addressed: its field is set
/// through a JSON pointer when a value is given, and the entry is deleted with an
/// explicit `null` pointer when cleared. Native entries the form does not show (extra
/// organizations, extra notes, their units and other fields) are never sent.
fn singleton_patches(
    existing: &Value,
    value: Option<&str>,
    field: &str,
    property: &str,
) -> Vec<(String, Value)> {
    let entries = existing.as_object();
    let displayed = entries
        .and_then(|entries| {
            entries
                .values()
                .find_map(|entry| entry.get(field).and_then(Value::as_str))
        })
        .map(str::to_owned);
    let wanted = non_empty(value);
    if wanted == displayed.as_deref() {
        return Vec::new();
    }
    let mut target: Option<String> = None;
    if let Some(entries) = entries {
        for (key, entry) in entries {
            if entry.get(field).and_then(Value::as_str).is_some() {
                target = Some(key.clone());
                break;
            }
        }
        if target.is_none() {
            target = entries.keys().next().cloned();
        }
    }
    match (wanted, target) {
        (Some(value), Some(key)) => vec![(format!("{property}/{key}/{field}"), json!(value))],
        (Some(value), None) => vec![(property.to_owned(), singleton_collection(value, field))],
        (None, Some(key)) => vec![(format!("{property}/{key}"), Value::Null)],
        (None, None) => Vec::new(),
    }
}

/// `{field: value}` for one collection entry.
fn entry_with(field: &str, value: &str) -> Value {
    let mut entry = Map::new();
    entry.insert(field.to_owned(), json!(value));
    Value::Object(entry)
}

/// `{"k1": {field: value}}` for one entry (create path).
fn singleton_collection(value: &str, field: &str) -> Value {
    let mut collection = Map::new();
    collection.insert("k1".into(), entry_with(field, value));
    Value::Object(collection)
}

/// The address-book membership set the form represents.
fn address_books_object(ids: &[String]) -> Value {
    let mut books = Map::new();
    for id in ids {
        let id = id.trim();
        if !id.is_empty() {
            books.insert(id.to_owned(), json!(true));
        }
    }
    Value::Object(books)
}

/// `{"k1": {field: value}, ...}` for a list of string values, preserving order.
fn indexed<'a>(values: impl Iterator<Item = &'a String>, field: &str) -> Value {
    let mut object = Map::new();
    for (index, value) in values.enumerate() {
        object.insert(format!("k{}", index + 1), entry_with(field, value));
    }
    Value::Object(object)
}

/* Validation */

fn validate_address_book_name(name: &str) -> AppResult<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::invalid(
            "address_book.name_required",
            "An address book needs a name",
        ));
    }
    if name.len() > 255 {
        return Err(AppError::invalid(
            "address_book.name_too_long",
            "The address book name is too long",
        ));
    }
    Ok(name)
}

fn validate_contact(input: &ContactInput) -> AppResult<&str> {
    let full_name = input.full_name.trim();
    if full_name.is_empty() {
        return Err(AppError::invalid(
            "contact.name_required",
            "A contact needs a name",
        ));
    }
    if full_name.len() > 255 {
        return Err(AppError::invalid(
            "contact.name_too_long",
            "The contact name is too long",
        ));
    }
    let address_books: BTreeSet<&str> = input
        .address_book_ids
        .iter()
        .map(String::as_str)
        .filter(|id| !id.trim().is_empty())
        .collect();
    if address_books.is_empty() {
        return Err(AppError::invalid(
            "contact.address_book_required",
            "A contact has to belong to at least one address book",
        ));
    }
    if input.emails.len() > MAX_VALUES || input.phones.len() > MAX_VALUES {
        return Err(AppError::invalid(
            "contact.too_many_values",
            "Too many addresses or phone numbers",
        ));
    }
    for email in &input.emails {
        let email = email.trim();
        if email.is_empty() || email.len() > 320 || !email.contains('@') {
            return Err(AppError::invalid(
                "contact.email_invalid",
                "An email address is not valid",
            ));
        }
    }
    for phone in &input.phones {
        if phone.trim().is_empty() || phone.len() > 64 {
            return Err(AppError::invalid(
                "contact.phone_invalid",
                "A phone number is not valid",
            ));
        }
    }
    Ok(full_name)
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn trimmed(value: &str) -> Option<&str> {
    non_empty(Some(value))
}

/* Set error mapping */

/// The first `notCreated`/`notUpdated`/`notDestroyed` entry, as `(type, description)`.
fn first_set_error(result: &Value) -> Option<(&str, &str)> {
    for key in ["notCreated", "notUpdated", "notDestroyed"] {
        if let Some(error) = result[key]
            .as_object()
            .and_then(|errors| errors.values().next())
        {
            return Some((
                error["type"].as_str().unwrap_or("error"),
                error["description"].as_str().unwrap_or_default(),
            ));
        }
    }
    None
}

fn contact_error(result: &Value) -> Option<AppError> {
    let (kind, description) = first_set_error(result)?;
    Some(match kind {
        "notFound" => AppError::NotFound("contact"),
        "invalidProperties" => AppError::invalid(
            "contact.invalid",
            if description.is_empty() {
                "The contact is invalid".to_owned()
            } else {
                description.to_owned()
            },
        ),
        "forbidden" => AppError::Forbidden,
        "overQuota" => AppError::conflict(
            "contact.quota_exceeded",
            "The contact exceeds the account quota",
        ),
        "objectIsLinked" => AppError::conflict(
            "contact.linked",
            "The contact is referenced by other native objects",
        ),
        _ => AppError::conflict(
            "contact.rejected",
            format!("Stalwart rejected the change: {kind} {description}")
                .trim()
                .to_owned(),
        ),
    })
}

fn address_book_error(result: &Value) -> Option<AppError> {
    let (kind, description) = first_set_error(result)?;
    Some(match kind {
        "notFound" => AppError::NotFound("address book"),
        "addressBookHasContents" => AppError::conflict(
            "address_book.has_contents",
            "The address book still holds contacts",
        ),
        "invalidProperties" => AppError::invalid(
            "address_book.invalid",
            if description.is_empty() {
                "The address book is invalid".to_owned()
            } else {
                description.to_owned()
            },
        ),
        "forbidden" => AppError::Forbidden,
        _ => AppError::conflict(
            "address_book.rejected",
            format!("Stalwart rejected the change: {kind} {description}")
                .trim()
                .to_owned(),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jmap::MAIL;

    fn create_input(uid: Option<&str>) -> ContactInput {
        serde_json::from_value(
            json!({"full_name": "Example Contact", "emails": ["contact@example.org"],
            "address_book_ids": ["book"], "uid": uid}),
        )
        .unwrap()
    }

    #[test]
    fn new_contacts_without_uid_have_unique_uuid_identity_before_native_create() {
        let first = create_card_from_input(&create_input(None)).unwrap();
        let second = create_card_from_input(&create_input(None)).unwrap();
        for card in [&first, &second] {
            let uid = card["uid"]
                .as_str()
                .expect("native create must receive a UID");
            let identity = sqlx::types::Uuid::parse_str(uid).unwrap();
            assert_eq!(
                identity.get_version(),
                Some(sqlx::types::uuid::Version::Random)
            );
            assert_eq!(identity.get_variant(), sqlx::types::uuid::Variant::RFC4122);
        }
        assert_ne!(first["uid"], second["uid"]);
    }

    #[test]
    fn native_import_preserves_unrepresented_metadata() {
        let card = json!({"@type":"Card","version":"1.0","uid":"stable",
            "media":{"photo":{"uri":"data:image/png;base64,AA==","kind":"photo"}},
            "organizations":{"o":{"name":"Example","units":[{"name":"Research"}]}},
            "x-example":{"label":"extension"}});
        let imported = import_card(&card, "book").unwrap();
        assert_eq!(imported["media"], card["media"]);
        assert_eq!(imported["organizations"], card["organizations"]);
        assert_eq!(imported["x-example"], card["x-example"]);
    }

    async fn full_name_call(axum::Json(request): axum::Json<Value>) -> axum::Json<Value> {
        let tuple = &request["methodCalls"][0];
        let method = tuple[0].as_str().unwrap();
        let args = &tuple[1];
        // The pinned native server omits FN from text search; its explicit
        // created sort can also return an empty unfiltered result for real cards.
        let mut response = match method {
            "ContactCard/query"
                if args["filter"]["text"].is_string() || args["sort"].is_array() =>
            {
                json!({"position":0,"total":0,"ids":[],"queryState":"q1"})
            }
            "ContactCard/query" => {
                json!({"position":0,"total":1,"ids":["existing"],"queryState":"q1"})
            }
            "ContactCard/get" => json!({"state":"s1","notFound":[],"list":[{
                "id":"existing","@type":"Card","version":"1.0",
                "name":{"full":"Only Full Name"},"addressBookIds":{"book":true},
                "emails":{"e1":{"address":"only@example.com"}}
            }]}),
            _ => panic!("unexpected method"),
        };
        response["accountId"] = json!("contacts");
        axum::Json(json!({"methodResponses":[[method,response,"0"]]}))
    }

    #[tokio::test]
    async fn full_name_only_existing_card_is_searchable() {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let router = axum::Router::new()
            .route("/jmap/session", axum::routing::get(pagination_session))
            .route("/jmap/", axum::routing::post(full_name_call));
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let transport = crate::jmap::JmapTransport::for_test_http(&crate::config::JmapSettings {
            base_url: format!("http://{address}").parse().unwrap(),
            connect_to: None,
        })
        .unwrap();
        let jmap = transport.bind("synthetic").await.unwrap();
        let all = list(&jmap, None, None, 0).await.unwrap();
        assert_eq!(
            all.total, 1,
            "native default listing must contain the existing card"
        );
        let page = list(&jmap, Some("full name"), None, 0).await.unwrap();
        assert_eq!(page.total, 1, "FN-only existing contact must match");
        assert_eq!(page.items[0].id, "existing");
        let suggestions = autocomplete(&jmap, "FULL NAME").await.unwrap();
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].id, "existing");
        server.abort();
    }

    #[derive(Default)]
    struct SearchFixture {
        cards: Vec<Value>,
        calls: Vec<Value>,
        revision: usize,
        error_method: Option<&'static str>,
        change_on_get: bool,
        page_size: usize,
        readback_override: Option<Value>,
    }

    async fn search_call(
        axum::extract::State(fixture): axum::extract::State<
            std::sync::Arc<std::sync::Mutex<SearchFixture>>,
        >,
        axum::Json(request): axum::Json<Value>,
    ) -> axum::Json<Value> {
        let mut fixture = fixture.lock().unwrap();
        fixture.calls.push(request.clone());
        let tuple = &request["methodCalls"][0];
        let method = tuple[0].as_str().unwrap();
        let args = &tuple[1];
        assert_eq!(args["accountId"], "contacts");
        if fixture.error_method == Some(method) {
            return axum::Json(json!({"methodResponses":[["error",{"type":"serverFail"},"0"]]}));
        }
        let mut response = match method {
            "ContactCard/set" => {
                let mut card = args["create"]["new"].clone();
                assert!(card.is_object());
                card["id"] = json!("created");
                fixture.cards.push(card);
                json!({"created": {"new": {"id": "created"}}, "notCreated": {}})
            }
            "ContactCard/query" => {
                assert!(args["filter"]["text"].is_null());
                let cards: Vec<_> = fixture
                    .cards
                    .iter()
                    .filter(|card| {
                        args["filter"]["inAddressBook"]
                            .as_str()
                            .is_none_or(|book| card["addressBookIds"][book] == true)
                    })
                    .collect();
                let ids: Vec<_> = cards
                    .iter()
                    .skip(usize::try_from(args["position"].as_u64().unwrap()).unwrap())
                    .take(fixture.page_size)
                    .map(|card| card["id"].clone())
                    .collect();
                json!({"position":args["position"],"total":cards.len(),"ids":ids,"queryState":format!("q{}",fixture.revision)})
            }
            "ContactCard/get" => {
                if fixture.change_on_get {
                    fixture.revision += 1;
                }
                let cards: Vec<_> = fixture
                    .cards
                    .iter()
                    .rev()
                    .filter(|card| args["ids"].as_array().unwrap().contains(&card["id"]))
                    .cloned()
                    .collect();
                fixture.readback_override.clone().unwrap_or_else(
                    || json!({"state":format!("s{}",fixture.revision),"notFound":[],"list":cards}),
                )
            }
            _ => panic!("unexpected contact method"),
        };
        response["accountId"] = json!("contacts");
        axum::Json(json!({"methodResponses":[[method,response,"0"]]}))
    }

    async fn search_fixture(
        cards: Vec<Value>,
    ) -> (
        UserJmap,
        tokio::task::JoinHandle<()>,
        std::sync::Arc<std::sync::Mutex<SearchFixture>>,
    ) {
        let fixture = std::sync::Arc::new(std::sync::Mutex::new(SearchFixture {
            cards,
            page_size: 80,
            ..SearchFixture::default()
        }));
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let router = axum::Router::new()
            .route("/jmap/session", axum::routing::get(pagination_session))
            .route("/jmap/", axum::routing::post(search_call))
            .with_state(fixture.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let transport = crate::jmap::JmapTransport::for_test_http(&crate::config::JmapSettings {
            base_url: format!("http://{address}").parse().unwrap(),
            connect_to: None,
        })
        .unwrap();
        (transport.bind("synthetic").await.unwrap(), server, fixture)
    }

    fn fn_card(id: &str, full: &str) -> Value {
        json!({"id":id,"@type":"Card","version":"1.0","name":{"full":full},
            "addressBookIds":{"book":true},"emails":{"e":{"address":"contact@example.com"}}})
    }

    #[tokio::test]
    async fn create_persists_generated_or_supplied_uid_and_reads_back_that_exact_identity() {
        for supplied in [None, Some("urn:uuid:73b2a8d7-5d14-48e1-a972-048b154eeae2")] {
            let (jmap, server, fixture) = search_fixture(vec![]).await;
            let input = create_input(supplied);
            let detail = create(&jmap, &input).await.unwrap();
            let native = fixture.lock().unwrap();
            let card = &native.calls[0]["methodCalls"][0][1]["create"]["new"];
            let uid = card["uid"].as_str().unwrap();
            assert_eq!(detail.uid.as_deref(), Some(uid));
            if let Some(supplied) = supplied {
                assert_eq!(uid, supplied);
            } else {
                assert_eq!(
                    sqlx::types::Uuid::parse_str(uid).unwrap().get_version(),
                    Some(sqlx::types::uuid::Version::Random)
                );
            }
            assert_eq!(native.calls.len(), 2);
            assert_eq!(
                native.calls[1]["methodCalls"][0][1]["ids"],
                json!(["created"])
            );
            assert_eq!(native.cards[0]["uid"], uid);
            assert_eq!(detail.emails, input.emails);
            let patch =
                update_card_from_input(&native.cards[0], &create_input(Some("different"))).unwrap();
            assert!(patch.get("uid").is_none());
            assert_eq!(native.cards[0]["uid"], uid);
            server.abort();
        }
    }

    #[tokio::test]
    async fn create_refuses_unconfirmed_readback_without_resending_or_inventing_identity() {
        let uid = "urn:uuid:73b2a8d7-5d14-48e1-a972-048b154eeae2";
        let valid = json!({"id": "created", "uid": uid});
        for response in [
            json!({"list": [], "notFound": ["created"]}),
            json!({"list": [{"id": "created"}], "notFound": []}),
            json!({"list": [{"id": "created", "uid": "different"}]}),
            json!({"list": [{"id": "foreign", "uid": uid}]}),
            json!({"list": [valid.clone(), valid.clone()]}),
            json!({"list": [valid.clone()], "notFound": ["created"]}),
            json!({"list": [valid], "notFound": "malformed"}),
        ] {
            let (jmap, server, fixture) = search_fixture(vec![]).await;
            fixture.lock().unwrap().readback_override = Some(response);
            assert!(matches!(
                create(&jmap, &create_input(Some(uid))).await,
                Err(AppError::Upstream(_))
            ));
            let native = fixture.lock().unwrap();
            assert_eq!(native.calls.len(), 2);
            assert_eq!(native.cards.len(), 1);
            assert_eq!(native.cards[0]["uid"], uid);
            server.abort();
        }
        let (jmap, server, fixture) = search_fixture(vec![]).await;
        fixture.lock().unwrap().error_method = Some("ContactCard/get");
        assert!(matches!(
            create(&jmap, &create_input(None)).await,
            Err(AppError::Upstream(_))
        ));
        assert_eq!(fixture.lock().unwrap().calls.len(), 2);
        server.abort();
    }

    #[tokio::test]
    async fn full_name_search_pages_all_201_matches_and_suggestions_stably() {
        let cards = (0..201)
            .rev()
            .map(|id| fn_card(&format!("c{id:03}"), "Same Full Name"))
            .collect();
        let (jmap, server, fixture) = search_fixture(cards).await;
        let first = list(&jmap, Some(" SAME name "), Some("book"), 0)
            .await
            .unwrap();
        assert_eq!(first.total, 201);
        assert_eq!(first.items.len(), 200);
        assert_eq!(first.next_position, Some(200));
        assert_eq!(first.items[0].id, "c000");
        assert_eq!(first.items[199].id, "c199");
        let second = list(&jmap, Some("same name"), Some("book"), 200)
            .await
            .unwrap();
        assert_eq!(second.total, 201);
        assert_eq!(second.position, 200);
        assert_eq!(second.items.len(), 1);
        assert_eq!(second.items[0].id, "c200");
        assert_eq!(second.next_position, None);
        let empty = list(&jmap, Some("same name"), None, 400).await.unwrap();
        assert_eq!(empty.total, 201);
        assert!(empty.items.is_empty());
        assert_eq!(empty.next_position, None);
        let suggestions = autocomplete(&jmap, "same name").await.unwrap();
        assert_eq!(suggestions.len(), 10);
        assert_eq!(suggestions[0].id, "c000");
        assert_eq!(suggestions[9].id, "c009");
        assert_eq!(fixture.lock().unwrap().calls.len(), 28); // 3 query/get pairs + final query per search
        assert!(
            list(&jmap, Some("same"), Some("other"), 0)
                .await
                .unwrap()
                .items
                .is_empty()
        );
        server.abort();
    }

    #[tokio::test]
    async fn full_name_search_reads_updates_and_removals_without_cache() {
        let (jmap, server, fixture) = search_fixture(vec![fn_card("one", "Old Name")]).await;
        assert_eq!(list(&jmap, Some("old"), None, 0).await.unwrap().total, 1);
        {
            let mut fixture = fixture.lock().unwrap();
            fixture.cards[0]["name"]["full"] = json!("Updated Name");
            fixture.revision += 1;
        }
        assert_eq!(list(&jmap, Some("old"), None, 0).await.unwrap().total, 0);
        assert_eq!(autocomplete(&jmap, "updated").await.unwrap().len(), 1);
        {
            let mut fixture = fixture.lock().unwrap();
            fixture.cards.clear();
            fixture.revision += 1;
        }
        assert!(autocomplete(&jmap, "updated").await.unwrap().is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn full_name_search_rejects_native_errors_and_changes_during_last_hydration() {
        let (jmap, server, fixture) = search_fixture(vec![fn_card("one", "Full Name")]).await;
        fixture.lock().unwrap().change_on_get = true;
        assert!(list(&jmap, Some("full"), None, 0).await.is_err());
        assert_eq!(fixture.lock().unwrap().calls.len(), 3);
        for method in ["ContactCard/query", "ContactCard/get"] {
            {
                let mut data = fixture.lock().unwrap();
                data.change_on_get = false;
                data.error_method = Some(method);
            }
            assert!(autocomplete(&jmap, "full").await.is_err());
        }
        server.abort();
    }

    #[test]
    fn full_name_matcher_uses_display_fields_and_all_query_words() {
        let mut card = fn_card("one", "Jane Doe");
        card["organizations"] = json!({"o":{"name":"Example Organization"}});
        card["phones"] = json!({"p":{"number":"+1 555 0100"}});
        let words = |text: &str| {
            text.split_whitespace()
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
        };
        for text in ["JANE doe", "doe example.com", "organization 0100"] {
            assert!(card_matches(&card, &words(text)));
        }
        assert!(!card_matches(&card, &words("jane absent")));
        card["notes"] = json!({"n":{"note":"InvisibleSearchTerm"}});
        assert!(!card_matches(&card, &words("invisiblesearchterm")));
    }

    #[test]
    fn search_snapshot_rejects_caps_nonprogress_duplicates_and_state_changes() {
        let page = json!({"position":0,"total":2,"ids":["one"],"queryState":"q1"});
        for invalid in [
            json!({"position":0,"total":10001,"ids":[],"queryState":"q1"}),
            json!({"position":0,"total":1,"ids":[],"queryState":"q1"}),
            json!({"position":0,"total":1,"ids":[42],"queryState":"q1"}),
            json!({"position":0,"total":2,"ids":["one","one"],"queryState":"q1"}),
            json!({"position":0,"total":1,"ids":["one"]}),
            json!({"position":0,"ids":[],"queryState":"q1"}),
        ] {
            assert!(SearchSnapshot::default().page(&invalid).is_err());
        }
        for invalid in [
            json!({"position":0,"total":2,"ids":["two"],"queryState":"q1"}),
            json!({"position":1,"total":2,"ids":["one"],"queryState":"q1"}),
            json!({"position":1,"total":2,"ids":["two"],"queryState":"q2"}),
            json!({"position":1,"total":3,"ids":["two"],"queryState":"q1"}),
        ] {
            let mut snapshot = SearchSnapshot::default();
            snapshot.page(&page).unwrap();
            assert!(snapshot.page(&invalid).is_err());
        }
        let mut snapshot = SearchSnapshot::default();
        snapshot.page(&page).unwrap();
        snapshot
            .page(&json!({"position":1,"total":2,"ids":["two"],"queryState":"q1"}))
            .unwrap();
        assert_eq!(snapshot.ids.len(), 2);
        assert!(
            snapshot
                .validate_query(&json!({"total":2,"queryState":"q2"}))
                .is_err()
        );
    }

    #[test]
    fn search_snapshot_requires_complete_unique_hydration_and_stable_card_state() {
        let ids = vec!["one".to_owned()];
        let valid = json!({"state":"s1","notFound":[],"list":[fn_card("one", "Name")]});
        for invalid in [
            json!({"notFound":[],"list":[fn_card("one", "Name")]}),
            json!({"state":"s1","notFound":[],"list":[]}),
            json!({"state":"s1","notFound":["one"],"list":[fn_card("one", "Name")]}),
            json!({"state":"s1","notFound":[],"list":[fn_card("other", "Name")]}),
            json!({"state":"s1","notFound":[],"list":[fn_card("one", "Name"),fn_card("one", "Name")]}),
        ] {
            assert!(SearchSnapshot::default().cards(&invalid, &ids).is_err());
        }
        let mut snapshot = SearchSnapshot::default();
        snapshot.cards(&valid, &ids).unwrap();
        let mut changed = valid;
        changed["state"] = json!("s2");
        assert!(snapshot.cards(&changed, &ids).is_err());
    }

    #[tokio::test]
    async fn full_name_search_bounds_small_native_pages() {
        let cards = (0..101)
            .map(|id| fn_card(&format!("c{id}"), "Name"))
            .collect();
        let (jmap, server, fixture) = search_fixture(cards).await;
        fixture.lock().unwrap().page_size = 1;
        assert!(list(&jmap, Some("name"), None, 0).await.is_err());
        assert_eq!(fixture.lock().unwrap().calls.len(), 200);
        server.abort();
    }

    #[test]
    fn contact_pagination_validates_position_and_keeps_native_membership() {
        let args = list_arguments(Some("book"), 200).unwrap();
        assert_eq!(args["position"], 200);
        assert_eq!(args["limit"], 200);
        assert_eq!(args["calculateTotal"], true);
        assert!(args.get("sort").is_none());
        assert_eq!(args["filter"], json!({"inAddressBook":"book"}));
        for position in [-1, i64::from(i32::MAX) + 1] {
            assert!(list_arguments(None, position).is_err());
        }
        for position in [0, i64::from(i32::MAX)] {
            assert!(list_arguments(None, position).is_ok());
        }
    }

    #[test]
    fn contact_pagination_preserves_query_order_and_advances_consumed_ids() {
        let ids = vec!["z".into(), "missing".into(), "a".into()];
        let cards = vec![
            json!({"id":"a","name":{"full":"Alpha"}}),
            json!({"id":"z","name":{"full":"Zara"}}),
        ];
        let page = contact_page(&json!({"position":200,"total":205}), &ids, &cards).unwrap();
        assert_eq!(page.position, 200);
        assert_eq!(page.total, 205);
        assert_eq!(page.next_position, Some(203));
        assert_eq!(
            page.items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["z", "a"]
        );
        let vanished = contact_page(&json!({"position":200,"total":205}), &ids, &[]).unwrap();
        assert!(vanished.items.is_empty());
        assert_eq!(vanished.next_position, Some(203));
    }

    #[test]
    fn contact_pagination_handles_capped_terminal_and_empty_native_pages() {
        let ids = vec!["one".into()];
        assert_eq!(
            contact_page(&json!({"position":0,"total":201}), &ids, &[])
                .unwrap()
                .next_position,
            Some(1)
        );
        assert_eq!(
            contact_page(&json!({"position":200,"total":201}), &ids, &[])
                .unwrap()
                .next_position,
            None
        );
        let empty = contact_page(&json!({"position":0,"total":200}), &[], &[]).unwrap();
        assert_eq!(empty.position, 0);
        assert_eq!(empty.total, 200);
        assert!(empty.items.is_empty());
        assert_eq!(empty.next_position, None);
        assert!(contact_page(&json!({"position":-1,"total":201}), &ids, &[]).is_err());
        assert!(contact_page(&json!({"position":0}), &ids, &[]).is_err());
    }

    async fn pagination_session() -> axum::Json<Value> {
        axum::Json(json!({
            "username":"user@example.com", "capabilities":{MAIL:{},CONTACTS:{}},
            "primaryAccounts":{MAIL:"mail",CONTACTS:"contacts"},
            "accounts":{
                "mail":{"isPersonal":true,"accountCapabilities":{MAIL:{}}},
                "contacts":{"isPersonal":true,"accountCapabilities":{CONTACTS:{}}}
            },
            "apiUrl":"/jmap/", "downloadUrl":"/blob/{accountId}/{blobId}/{name}?type={type}", "uploadUrl":"/upload/{accountId}/"
        }))
    }

    async fn pagination_call(
        axum::extract::State(calls): axum::extract::State<
            std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
        >,
        axum::Json(request): axum::Json<Value>,
    ) -> axum::Json<Value> {
        let tuple = &request["methodCalls"][0];
        let method = tuple[0].as_str().unwrap();
        calls.lock().unwrap().push(request.clone());
        let mut response = match method {
            "ContactCard/query" => {
                json!({"position":tuple[1]["position"],"total":203,"ids":["z","a"]})
            }
            "ContactCard/get" => {
                json!({"list":[{"id":"a","name":{"full":"Alpha"},"addressBookIds":{"book":true}},{"id":"z","name":{"full":"Zara"},"addressBookIds":{"book":true}}]})
            }
            _ => panic!("unexpected contact method"),
        };
        response["accountId"] = json!("contacts");
        axum::Json(json!({"methodResponses":[[method,response,"0"]]}))
    }

    #[tokio::test]
    async fn contact_pagination_threads_position_and_hydrates_in_native_order() {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = axum::Router::new()
            .route("/jmap/session", axum::routing::get(pagination_session))
            .route("/jmap/", axum::routing::post(pagination_call))
            .with_state(calls.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let transport = crate::jmap::JmapTransport::for_test_http(&crate::config::JmapSettings {
            base_url: format!("http://{address}").parse().unwrap(),
            connect_to: None,
        })
        .unwrap();
        let jmap = transport.bind("synthetic").await.unwrap();
        assert_eq!(jmap.account_binding().mail.as_deref(), Some("mail"));
        assert_eq!(jmap.account_binding().contacts.as_deref(), Some("contacts"));
        let page = list(&jmap, None, Some("book"), 200).await.unwrap();
        server.abort();
        assert_eq!(page.next_position, Some(202));
        assert_eq!(
            page.items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["z", "a"]
        );
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["methodCalls"][0][1]["position"], 200);
        assert_eq!(
            calls[0]["methodCalls"][0][1]["filter"],
            json!({"inAddressBook":"book"})
        );
        assert_eq!(calls[0]["methodCalls"][0][1]["accountId"], "contacts");
        assert_eq!(calls[1]["methodCalls"][0][1]["ids"], json!(["z", "a"]));
    }

    #[test]
    fn normalizes_a_jscontact_card() {
        let card = json!({
            "id": "c1",
            "uid": "urn:uuid:1",
            "kind": "individual",
            "name": {"full": "Jane Doe", "components": [{"kind": "given", "value": "Jane"}]},
            "emails": {"k2": {"address": "jane@example.org"}, "k1": {"address": "jane@example.com"}},
            "phones": {"k1": {"number": "+1-555-0100"}},
            "organizations": {"k1": {"name": "Example"}},
            "notes": {"k1": {"note": "Hi"}},
            "addressBookIds": {"b2": true, "b1": true}
        });
        let detail = card_detail(&card);
        assert_eq!(detail.full_name, "Jane Doe");
        assert_eq!(detail.given_name.as_deref(), Some("Jane"));
        assert_eq!(
            detail.emails,
            vec!["jane@example.com".to_owned(), "jane@example.org".to_owned()]
        );
        assert_eq!(detail.organization.as_deref(), Some("Example"));
        assert_eq!(detail.address_book_ids, vec!["b1", "b2"]);
    }

    #[test]
    fn composes_a_missing_full_name_from_components() {
        let card = json!({"name": {"components": [{"kind": "given", "value": "John"}, {"kind": "surname", "value": "Doe"}]}});
        assert_eq!(card_detail(&card).full_name, "John Doe");
    }

    #[test]
    fn builds_a_create_card_without_empty_collections() {
        let input = ContactInput {
            full_name: " Jane Doe ".into(),
            given_name: Some("Jane".into()),
            surname: None,
            organization: None,
            emails: vec!["jane@example.com".into()],
            phones: vec![],
            notes: None,
            address_book_ids: vec!["b1".into()],
            uid: Some("urn:uuid:1".into()),
        };
        let created = create_card_from_input(&input).unwrap();
        assert_eq!(created["@type"], "Card");
        assert_eq!(created["version"], "1.0");
        assert_eq!(created["uid"], "urn:uuid:1");
        assert_eq!(created["name"]["full"], "Jane Doe");
        assert_eq!(created["emails"]["k1"]["address"], "jane@example.com");
        assert_eq!(created["addressBookIds"]["b1"], true);
        // Create omits an empty organization or note instead of sending it empty.
        assert!(created.get("organizations").is_none());
        assert!(created.get("notes").is_none());

        let with = ContactInput {
            organization: Some("Acme".into()),
            notes: Some("Hi".into()),
            ..input.clone()
        };
        let created = create_card_from_input(&with).unwrap();
        assert_eq!(created["organizations"]["k1"]["name"], "Acme");
        assert_eq!(created["notes"]["k1"]["note"], "Hi");
    }

    /// A card exercising every native detail the form cannot show.
    fn complex_card() -> Value {
        json!({
            "id": "c1",
            "uid": "urn:uuid:1",
            "kind": "individual",
            "name": {
                "full": "Dr. Sarah Johnson",
                "isOrdered": true,
                "components": [
                    {"kind": "title", "value": "Dr."},
                    {"kind": "given", "value": "Sarah"},
                    {"kind": "given2", "value": "Marie"},
                    {"kind": "surname", "value": "Johnson"},
                    {"kind": "credential", "value": "Ph.D."}
                ]
            },
            "nicknames": {"n1": {"name": "Sadie"}},
            "keywords": {"Work": true},
            "members": {"urn:uuid:other": true},
            "emails": {
                "e1": {"address": "sarah@example.com", "contexts": {"work": true}, "pref": 1, "prodid": "x"},
                "e2": {"address": "sarahj@example.org", "contexts": {"private": true}}
            },
            "phones": {"p1": {"number": "+1-555-0100", "features": {"mobile": true}}},
            "organizations": {
                "o1": {"name": "Acme", "units": [{"name": "Research"}]},
                "o2": {"name": "Beta"}
            },
            "notes": {"n1": {"note": "First"}, "n2": {"note": "Second"}},
            "addressBookIds": {"b1": true, "b2": true}
        })
    }

    #[test]
    fn update_preserves_unrepresented_native_fields() {
        let card = complex_card();
        let input = ContactInput {
            full_name: "Sarah O'Connor".into(),
            given_name: Some("Sarah".into()),
            surname: Some("O'Connor".into()),
            organization: Some("Acme".into()),
            emails: vec!["sarahj@example.org".into(), "sarah@example.com".into()],
            phones: vec!["+1-555-0100".into()],
            notes: Some("First".into()),
            address_book_ids: vec!["b1".into(), "b2".into()],
            uid: Some("urn:uuid:1".into()),
        };
        let patch = update_card_from_input(&card, &input).unwrap();

        // Identity and the card's own kind are never patched.
        assert!(patch.get("uid").is_none());
        assert!(patch.get("kind").is_none());
        assert!(patch.get("id").is_none());
        // The displayed name changes, but every other native name part survives.
        assert_eq!(patch["name"]["full"], "Sarah O'Connor");
        assert_eq!(patch["name"]["isOrdered"], true);
        let components = patch["name"]["components"].as_array().unwrap();
        assert!(
            components
                .iter()
                .any(|c| c["kind"] == "title" && c["value"] == "Dr.")
        );
        assert!(
            components
                .iter()
                .any(|c| c["kind"] == "credential" && c["value"] == "Ph.D.")
        );
        assert!(
            components
                .iter()
                .any(|c| c["kind"] == "given2" && c["value"] == "Marie")
        );
        assert_eq!(
            components.iter().find(|c| c["kind"] == "given").unwrap()["value"],
            "Sarah"
        );
        assert_eq!(
            components.iter().find(|c| c["kind"] == "surname").unwrap()["value"],
            "O'Connor"
        );
        // Email ids and their contexts/preferences/product ids are preserved.
        assert_eq!(patch["emails"]["e1"]["contexts"]["work"], true);
        assert_eq!(patch["emails"]["e1"]["pref"], 1);
        assert_eq!(patch["emails"]["e1"]["prodid"], "x");
        assert_eq!(patch["emails"]["e2"]["contexts"]["private"], true);
        assert_eq!(patch["phones"]["p1"]["features"]["mobile"], true);
        // Unrepresented top-level properties are not sent, so native keeps them.
        assert!(patch.get("nicknames").is_none());
        assert!(patch.get("keywords").is_none());
        assert!(patch.get("members").is_none());
        // The shown organization and note are unchanged, so the whole collections are left alone.
        assert!(patch.get("organizations").is_none());
        assert!(patch.get("notes").is_none());
    }

    #[test]
    fn update_clears_only_the_shown_organization_and_note() {
        let card = complex_card();
        let input = ContactInput {
            full_name: "Dr. Sarah Johnson".into(),
            given_name: Some("Sarah".into()),
            surname: Some("Johnson".into()),
            organization: None,
            emails: vec!["sarah@example.com".into(), "sarahj@example.org".into()],
            phones: vec!["+1-555-0100".into()],
            notes: None,
            address_book_ids: vec!["b1".into(), "b2".into()],
            uid: None,
        };
        let patch = update_card_from_input(&card, &input).unwrap();
        // The shown entries (o1/n1) are deleted by explicit null pointers; the other
        // native entries are never sent and therefore survive.
        assert_eq!(patch.get("organizations/o1"), Some(&json!(null)));
        assert_eq!(patch.get("notes/n1"), Some(&json!(null)));
        assert!(patch.get("organizations").is_none());
        assert!(patch.get("notes").is_none());
        assert!(patch.get("organizations/o2").is_none());
        assert!(patch.get("notes/n2").is_none());

        // A single-entry collection is cleared with an explicit null; setting a new
        // value targets the same entry through a pointer, preserving its other fields.
        let single = json!({
            "name": {"full": "Solo"},
            "organizations": {"o1": {"name": "Solo", "units": [{"name": "One"}]}},
            "notes": {"n1": {"note": "Only"}},
            "addressBookIds": {"b1": true}
        });
        let patch = update_card_from_input(&single, &input).unwrap();
        assert_eq!(patch.get("organizations/o1"), Some(&json!(null)));
        assert_eq!(patch.get("notes/n1"), Some(&json!(null)));

        let renamed = ContactInput {
            organization: Some("NewCo".into()),
            notes: Some("Fresh".into()),
            ..input.clone()
        };
        let patch = update_card_from_input(&single, &renamed).unwrap();
        assert_eq!(patch.get("organizations/o1/name"), Some(&json!("NewCo")));
        assert_eq!(patch.get("notes/n1/note"), Some(&json!("Fresh")));
        assert!(patch.get("organizations").is_none());
        assert!(patch.get("notes").is_none());
    }

    #[test]
    fn update_keeps_entry_ids_for_unchanged_values() {
        let card = json!({
            "name": {"full": "X"},
            "emails": {
                "e1": {"address": "a@example.com", "pref": 1},
                "e2": {"address": "b@example.com", "contexts": {"work": true}, "pref": 2}
            },
            "addressBookIds": {"b1": true}
        });
        let base = ContactInput {
            full_name: "X".into(),
            given_name: None,
            surname: None,
            organization: None,
            emails: vec![],
            phones: vec![],
            notes: None,
            address_book_ids: vec!["b1".into()],
            uid: None,
        };

        let same = ContactInput {
            emails: vec!["b@example.com".into(), "a@example.com".into()],
            ..base.clone()
        };
        let patch = update_card_from_input(&card, &same).unwrap();
        assert_eq!(patch["emails"].as_object().unwrap().len(), 2);
        assert_eq!(patch["emails"]["e1"]["pref"], 1);
        assert_eq!(patch["emails"]["e2"]["contexts"]["work"], true);

        let removed = ContactInput {
            emails: vec!["a@example.com".into()],
            ..base.clone()
        };
        let patch = update_card_from_input(&card, &removed).unwrap();
        assert!(patch["emails"].get("e2").is_none());
        assert_eq!(patch["emails"]["e1"]["pref"], 1);

        // Editing one address while the counts stay equal keeps the original entry id
        // and its metadata.
        let edited = ContactInput {
            emails: vec!["a@example.com".into(), "c@example.com".into()],
            ..base.clone()
        };
        let patch = update_card_from_input(&card, &edited).unwrap();
        assert_eq!(patch["emails"].as_object().unwrap().len(), 2);
        assert_eq!(patch["emails"]["e1"]["pref"], 1);
        assert_eq!(patch["emails"]["e2"]["address"], "c@example.com");
        assert_eq!(patch["emails"]["e2"]["contexts"]["work"], true);
        assert_eq!(patch["emails"]["e2"]["pref"], 2);
        assert!(patch["emails"].get("k1").is_none());

        // A genuine addition (all unmatched values, no leftover entry) gets a fresh id.
        let added = ContactInput {
            emails: vec![
                "a@example.com".into(),
                "b@example.com".into(),
                "c@example.com".into(),
            ],
            ..base.clone()
        };
        let patch = update_card_from_input(&card, &added).unwrap();
        assert_eq!(patch["emails"]["e1"]["pref"], 1);
        assert_eq!(patch["emails"]["e2"]["contexts"]["work"], true);
        assert_eq!(patch["emails"]["k1"]["address"], "c@example.com");

        // Removing one value while adding another cannot be attributed safely.
        let ambiguous = ContactInput {
            emails: vec![
                "a@example.com".into(),
                "c@example.com".into(),
                "d@example.com".into(),
            ],
            ..base
        };
        assert!(update_card_from_input(&card, &ambiguous).is_err());
    }

    #[test]
    fn update_only_touches_the_first_repeated_name_component() {
        let card = json!({
            "name": {
                "full": "Ann Maria Smith",
                "components": [
                    {"kind": "given", "value": "Ann"},
                    {"kind": "given", "value": "Maria"},
                    {"kind": "surname", "value": "Smith"},
                    {"kind": "title", "value": "Dr."}
                ]
            },
            "addressBookIds": {"b1": true}
        });
        // The projection shows only the first component of each kind.
        let detail = card_detail(&card);
        assert_eq!(detail.given_name.as_deref(), Some("Ann"));
        assert_eq!(detail.surname.as_deref(), Some("Smith"));

        let base = ContactInput {
            full_name: "Ann Maria Smith".into(),
            given_name: Some("Ann".into()),
            surname: Some("Smith".into()),
            organization: None,
            emails: vec![],
            phones: vec![],
            notes: None,
            address_book_ids: vec!["b1".into()],
            uid: None,
        };
        // Unchanged: every given component stays, including the middle name.
        let patch = update_card_from_input(&card, &base).unwrap();
        let given = |patch: &Value| -> Vec<String> {
            patch["name"]["components"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|component| component["kind"] == "given")
                .map(|component| component["value"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(given(&patch), vec!["Ann".to_owned(), "Maria".to_owned()]);

        // Editing rewrites only the first given; the middle name and title survive.
        let renamed = ContactInput {
            given_name: Some("Anne".into()),
            ..base.clone()
        };
        let patch = update_card_from_input(&card, &renamed).unwrap();
        let components = patch["name"]["components"].as_array().unwrap();
        assert_eq!(components[0]["value"], "Anne");
        assert_eq!(components[1]["value"], "Maria");
        assert!(
            components
                .iter()
                .any(|c| c["kind"] == "title" && c["value"] == "Dr.")
        );

        // Clearing removes only the first given; the unknown middle name stays.
        let cleared = ContactInput {
            given_name: None,
            ..base
        };
        let patch = update_card_from_input(&card, &cleared).unwrap();
        assert_eq!(given(&patch), vec!["Maria".to_owned()]);
    }

    #[test]
    fn update_rejects_multiple_replacement_edits_in_display_order() {
        // Native map order is e1 (z@example.org) then e2 (a@example.org); the form
        // shows them sorted as [a@example.org, z@example.org]. Editing both rows to
        // [b, y] cannot be attributed safely and must not pair e1<-b, e2<-y.
        let card = json!({
            "name": {"full": "Order"},
            "emails": {
                "e1": {"address": "z@example.org", "contexts": {"work": true}, "pref": 1},
                "e2": {"address": "a@example.org", "contexts": {"private": true}, "pref": 2}
            },
            "phones": {
                "p1": {"number": "z-phone", "features": {"work": true}},
                "p2": {"number": "a-phone", "features": {"mobile": true}}
            },
            "addressBookIds": {"b1": true}
        });
        let base = ContactInput {
            full_name: "Order".into(),
            given_name: None,
            surname: None,
            organization: None,
            emails: vec!["z@example.org".into(), "a@example.org".into()],
            phones: vec!["z-phone".into(), "a-phone".into()],
            notes: None,
            address_book_ids: vec!["b1".into()],
            uid: None,
        };

        // Both rows edited: two replacements are ambiguous.
        let both = ContactInput {
            emails: vec!["b@example.org".into(), "y@example.org".into()],
            phones: vec!["b-phone".into(), "y-phone".into()],
            ..base.clone()
        };
        assert_eq!(
            update_card_from_input(&card, &both).unwrap_err().code(),
            "contact.edit_unsupported"
        );

        // The shared helper rejects the same class for phones alone.
        let phones_only = ContactInput {
            phones: vec!["b-phone".into(), "y-phone".into()],
            ..base.clone()
        };
        assert_eq!(
            update_card_from_input(&card, &phones_only)
                .unwrap_err()
                .code(),
            "contact.edit_unsupported"
        );

        // One changed row stays unambiguous: the new value belongs to the only
        // leftover native entry, whose id, context and preference survive.
        let single = ContactInput {
            emails: vec!["a@example.org".into(), "y@example.org".into()],
            phones: vec!["a-phone".into(), "y-phone".into()],
            ..base
        };
        let patch = update_card_from_input(&card, &single).unwrap();
        assert_eq!(patch["emails"]["e1"]["address"], "y@example.org");
        assert_eq!(patch["emails"]["e1"]["contexts"]["work"], true);
        assert_eq!(patch["emails"]["e1"]["pref"], 1);
        assert_eq!(patch["emails"]["e2"]["address"], "a@example.org");
        assert!(patch["emails"].get("k1").is_none());
        assert_eq!(patch["phones"]["p1"]["number"], "y-phone");
        assert_eq!(patch["phones"]["p1"]["features"]["work"], true);
        assert_eq!(patch["phones"]["p2"]["number"], "a-phone");
    }

    #[test]
    fn rejects_invalid_input() {
        let base = ContactInput {
            full_name: String::new(),
            given_name: None,
            surname: None,
            organization: None,
            emails: vec![],
            phones: vec![],
            notes: None,
            address_book_ids: vec!["b1".into()],
            uid: None,
        };
        assert!(create_card_from_input(&base).is_err());
        let no_book = ContactInput {
            full_name: "A".into(),
            address_book_ids: vec![],
            ..base
        };
        assert!(create_card_from_input(&no_book).is_err());
        let bad_email = ContactInput {
            full_name: "A".into(),
            address_book_ids: vec!["b1".into()],
            emails: vec!["not-an-email".into()],
            ..no_book
        };
        assert!(create_card_from_input(&bad_email).is_err());
    }

    #[test]
    fn maps_native_set_errors() {
        let not_found = json!({"notUpdated": {"c1": {"type": "notFound", "description": "no"}}});
        assert!(matches!(
            contact_error(&not_found),
            Some(AppError::NotFound(_))
        ));
        let contents = json!({"notDestroyed": {"b1": {"type": "addressBookHasContents"}}});
        assert!(address_book_error(&contents).is_some());
        assert!(address_book_error(&json!({"destroyed": ["b1"]})).is_none());
    }
}
