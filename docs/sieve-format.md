# Starmin Sieve script format

The panel stores a mailbox's delivery rules as a Sieve script named `starmin` in that
mailbox. The same script can be produced by other tools (for example a migration) as long as it
follows this format: the panel then shows and edits it as usual.

## The marker

The **first line** of the script is a comment that carries the model:

```text
# starmin-rules v1 <base64url(JSON of DeliveryRules)>
```

* `# starmin-rules v1 ` is the exact prefix (note the trailing space).
* The rest of the line is the JSON model below, UTF-8 encoded and then base64url encoded
  (RFC 4648 §5) **without** padding (`-` and `_` instead of `+` and `/`).
* Everything after the marker line is the rendered Sieve. The panel never reads the model from
  the Sieve body: only the marker line is authoritative. A script without a readable marker is
  treated as a foreign script and is shown read-only.
* A JSON object is serialised with the fields in the order listed below, so a model always
  produces the same marker.

## The model

The tables below describe persisted markers. A missing offset in a marker means UTC;
reading an existing script never applies a deployment default. API writes instead resolve
an omitted `utc_offset` in `forward_window` or `auto_reply` using
`rules.default_utc_offset` (initially `+0300`, GMT+3). Configure it in TOML or with
`STARMIN__RULES__DEFAULT_UTC_OFFSET`; invalid offsets prevent startup. Explicit API offsets
remain valid and are preserved. Empty strings and null are not omissions.
Rule requests and their non-null `forward_window`/`auto_reply`/`condition` values must be
JSON objects. Sequence-shaped values are rejected with `rules.invalid_request`;
they cannot bypass the configured default by using positional struct decoding.

Both rules GET/PUT responses expose `default_utc_offset`. The administrative and personal
forms use that value for new periods and show a read-only time-zone hint, not an offset input.
An existing period displays and retains its saved offset when edited. Changing the default
does not rewrite Sieve scripts or change calendar IANA time zones. Successful saves persist
explicit offsets, so a later configuration change cannot move the period's date boundaries.

`DeliveryRules`:

| Field | Type | Default | Meaning |
| --- | --- | --- | --- |
| `keep_copy` | bool | `false` | Deliver a copy to the mailbox itself |
| `forward_to` | string[] | `[]` | Addresses to redirect to (at most 10) |
| `blocked_attachment_extensions` | string[] or omitted | `[]` | Filename extensions quarantined before forwarding or auto-reply |
| `quarantine_spam` | bool or omitted | `false` | Quarantine mail that Stalwart classifies as spam before forwarding or auto-reply |
| `forward_window` | `ForwardWindow` or omitted | omitted | Redirect only inside this inclusive date range; outside it the implicit local keep applies |
| `condition` | `DeliveryCondition` or omitted | omitted | Run forwarding, discard and auto-reply only for matching messages; quarantine stays first and unaffected |
| `auto_reply` | `AutoReply` or omitted | omitted | Automatic reply while away |

`DeliveryCondition` (at least one field must be present; all present fields must match):

| Field | Type | Default | Meaning |
| --- | --- | --- | --- |
| `from` | string or omitted | no sender filter | Exact `From` address, compared case-insensitively against the parsed address |
| `from_domain` | string or omitted | no domain filter | `From` domain, compared case-insensitively against the parsed domain part |
| `subject_contains` | string or omitted | no subject filter | Case-insensitive substring of the `Subject` header |

`ForwardWindow` (at least one date must be present, and `forward_to` must not be empty):

| Field | Type | Default | Meaning |
| --- | --- | --- | --- |
| `start_date` | `YYYY-MM-DD` or omitted | no lower bound | First day redirects run, inclusive |
| `end_date` | `YYYY-MM-DD` or omitted | no upper bound | Last day redirects run, inclusive |
| `utc_offset` | string `+HHMM`/`-HHMM` | `+0000` | Zone used for the date comparison |

`AutoReply`:

| Field | Type | Default | Meaning |
| --- | --- | --- | --- |
| `subject` | string | — | Reply subject; `{subject}` becomes the original subject |
| `body` | string | — | Plain-text reply body |
| `from` | string or omitted | the mailbox's own address | Reply `From` |
| `start_date` | `YYYY-MM-DD` or omitted | no lower bound | First day a reply is sent, inclusive |
| `end_date` | `YYYY-MM-DD` or omitted | no upper bound | Last day a reply is sent, inclusive |
| `utc_offset` | string `+HHMM`/`-HHMM` | `+0000` | Zone the date window is evaluated in |
| `interval_days` | integer ≥ 0 | `0` | `0` replies to every message, otherwise at most one reply per N days |
| `extra_addresses` | string[] | `[]` | Addresses besides the mailbox's own that count as "to me" |

Example, before base64url encoding:

```json
{
  "keep_copy": true,
  "forward_to": ["colleague@example.org"],
  "auto_reply": {
    "subject": "Re: {subject}",
    "body": "I am away until Monday.",
    "from": "desk@example.org",
    "start_date": "2026-08-01",
    "end_date": "2026-08-15",
    "utc_offset": "+0300",
    "interval_days": 1,
    "extra_addresses": []
  }
}
```

## The rendered Sieve body

The body is generated from the model, deterministically (no ordering that depends on map
iteration), and the panel regenerates it on every save, so hand edits below the marker line are
lost on the next save.

`require` lists only the extensions the body uses, sorted:

| Body uses | Extension |
| --- | --- |
| `redirect :copy` | `copy` |
| `vacation` | `vacation` |
| `vacation :seconds` (`interval_days` = 0) | `vacation-seconds` |
| `set` for `{subject}` | `variables` |
| `currentdate` (`start_date`/`end_date`) | `date`, `relational` |
| Attachment quarantine | `fileinto`, `foreverypart`, `mailbox`, `mime`, `special-use` |
| Server spam classification | `spamtestplus`, `relational`, `comparator-i;ascii-numeric` |
| Spam quarantine | Server spam classification extensions plus `fileinto`, `mailbox`, `special-use` |

Spam filtering uses the native `spamtest :percent :value "ge" :comparator "i;ascii-numeric" "50"`
test. Stalwart maps its configured spam threshold to 50%; starmin does not parse spam headers,
set an independent score threshold or enable the server's classifier. A message without a
server classification tests as zero and does not match, even if it supplies `X-Spam-*` headers.
Stalwart does not classify authenticated SMTP submissions; imported or otherwise unclassified
mail is not covered by this test.

When `quarantine_spam` is true, matching messages are filed to Junk and the script stops
before attachment inspection, redirects, discard, date windows or vacation. The whole message
is retained even when `keep_copy` is false. The switch defaults to false and is omitted from
the marker when false. It is independent of the filename filter, and existing scripts are not
rewritten until the operator saves them.

Attachment filtering (only when `blocked_attachment_extensions` is non-empty):

* Extensions contain 1–32 ASCII letters or digits, without a dot. Validation trims,
  lowercases, sorts and deduplicates them; at most 20 distinct extensions are accepted.
* Before all other delivery actions, `foreverypart` tests the decoded `filename` parameter
  of `Content-Disposition` and `name` parameter of `Content-Type` with case-insensitive
  `*.extension` patterns. Multipart children are included.
* A match files the whole message with `fileinto :create :specialuse "\\Junk" "Junk Mail"`
  and stops the script. It is not forwarded, discarded or answered, even when `keep_copy`
  is false. The original MIME is not rewritten.
* Enclosed `message/rfc822` and `message/global` parts also trigger quarantine while the
  filter is enabled: MIME iteration does not inspect their inner messages. This prevents
  wrapping a prohibited file inside an attached email to bypass the filter.
* An empty list disables the filter. This is a filename filter, not antivirus scanning,
  archive inspection, content-type detection or an individual attachment size limit.

Forwarding:

* `keep_copy` and forwards → one `redirect :copy "<address>";` per address (the local copy is
  kept).
* forwards and no `keep_copy` → `redirect "<address>";` (a plain redirect cancels the implicit
  keep).
* `forward_window` → wrap redirects in `if allof (currentdate ...) { ... }`. Outside the
  window no redirect runs, so the implicit keep delivers to the mailbox even if `keep_copy` is
  false. A dated redirect with `keep_copy` true uses `redirect :copy` inside the same condition.
* no forwards and no `keep_copy` → `discard;`.
* no forwards and `keep_copy` → no statement; the implicit keep delivers.

Conditions:

* A `condition` wraps the forwarding, `discard` and auto-reply statements in one
  `if <condition> { ... }` block. Outside it no redirect, discard or reply runs, so the
  implicit keep delivers to the mailbox. Quarantine above stays outside and before the block;
  a quarantined message never reaches it.
* `from` becomes `address :all :is :comparator "i;ascii-casemap" "from" "<value>"`: the parsed
  `From` address compared exactly and case-insensitively.
* `from_domain` becomes `address :domain :is :comparator "i;ascii-casemap" "from" "<value>"`:
  the parsed `From` domain part compared exactly and case-insensitively.
* `subject_contains` becomes `header :contains :comparator "i;ascii-casemap" "subject" "<value>"`:
  a case-insensitive substring of the `Subject` header.
* Several fields are combined with `allof (...)`. Values are trimmed and lower-cased before
  rendering; the comparator makes the match case-insensitive. The panel never emits `:regex`
  and never implies a substring match where an exact address was asked for: `from` and
  `from_domain` are exact (`:is`), `subject_contains` is an explicit substring (`:contains`).

Auto-reply (only when `auto_reply` is present):

* The `vacation` runs under the negated native spam test above, even when `quarantine_spam`
  is false. Server-classified spam is not answered; unclassified mail can receive a reply.
  Supplied `X-Spam-*` headers neither trigger nor suppress the reply.
* The recipients are the mailbox's own addresses (primary and aliases) plus `extra_addresses`,
  passed as `:addresses [...]`.
* `{subject}` in `subject` enables the `variables` extension and adds, before the reply:

  ```sieve
  set "subj" "";
  if header :matches "subject" "*" {
      set "subj" "${1}";
  }
  ```

  Declare `subj` in the outer scope so the captured value remains available to the later
  `vacation` action. A missing Subject leaves it empty. The reply then uses the substituted
  subject, e.g. `:subject "Re: ${subj}"`.
* A `start_date`/`end_date` window becomes `currentdate :zone "<utc_offset>" :value "ge" "date"
  "<start>"` / `:value "le" "date" "<end>"`.

Example body for the model above:

```sieve
# starmin-rules v1 <base64url(JSON of DeliveryRules)>
require ["comparator-i;ascii-numeric", "copy", "date", "relational", "spamtestplus", "vacation", "variables"];

set "subj" "";
if header :matches "subject" "*" {
    set "subj" "${1}";
}
redirect :copy "colleague@example.org";
if allof (
    not spamtest :percent :value "ge" :comparator "i;ascii-numeric" "50",
    currentdate :zone "+0300" :value "ge" "date" "2026-08-01",
    currentdate :zone "+0300" :value "le" "date" "2026-08-15") {
    vacation :days 1 :subject "Re: ${subj}" :from "desk@example.org" :addresses ["me@example.com", "alias@example.com"] "I am away until Monday.";
}
```

## Validation

The panel rejects, before saving:

* a forward target that is not a full `local@domain` address, or that belongs to the mailbox
  itself (it would loop), or more than 10 distinct forward targets;
* `from`, if present, that is not a full address;
* a `start_date`/`end_date` that is not `YYYY-MM-DD`, or a start after the end;
* a `forward_window` with neither bound, or one without forwarding addresses;
* a `condition` with no field set, a blank or over-long value (1–255 characters), or a `from`
  that is not a full `local@domain` address;
* a condition domain with empty labels, wildcards, whitespace, address syntax, leading/trailing
  hyphens or labels longer than 63 bytes;
* a `utc_offset` that is not `+HHMM`/`-HHMM`, with hours `00`–`23` and minutes `00`–`59`;
* any condition value, address, reply subject or body containing `${`: the marker is rendered with the `variables` extension,
  and user text must not carry variable syntax of its own. Only the panel's own substitutions
  (`${subj}`, `${1}`) appear in the rendered script.
* invalid attachment extensions, or more than 20 distinct ones.

`"` and `\` in any rendered string are escaped; every other character is kept as is.

## Deployment notes

* The script is written through JMAP `SieveScript/set` with `onSuccessActivateScript`, and read
  with `SieveScript/get`; the blob is uploaded with the mailbox's `uploadUrl`.
* Stalwart's `maxNumberRedirects` may default to 1, limiting how many `redirect` actions one
  message evaluation performs. The panel does not work around it.
* A server that does not implement `SieveScript/validate` still accepts the script; the panel
  treats the pre-check as best effort.
