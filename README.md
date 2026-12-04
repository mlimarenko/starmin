# Starmin

Administration and personal webmail for the [Stalwart](https://stalw.art) mail server. Administration covers the day-to-day
work of a mail administrator — mailboxes, addresses, mailing lists, forwarding and auto-reply,
reading a mailbox for support, the delivery queue — and talks to Stalwart only through its API.
The global spam settings are available in the panel; server listeners and
certificates are managed by the deployment rather than edited in the panel.

Status: early development.

Personal webmail is included, not full Thunderbird parity. The
[webmail contract and feature matrix](docs/webmail.md) record the boundaries.

## Features

| Section | What an operator can do |
| --- | --- |
| Mailboxes | Search by substring, view usage and quota, create, edit description, quota and aliases, set a password, lock/unlock sign-in and sending, delete one mailbox or every selected mailbox |
| Addresses and lists | Mailing lists: members, aliases, create, delete, authenticated sender rules |
| Native directory | Manage groups and calendar resources, their aliases and resource delegates with directory permissions. Changing membership or delegates also requires permission to read mail. Administrators can view stored native roles and OAuth registrations without exposing client secrets. |
| Delivery rules | Quarantine server-classified spam or prohibited attachment filenames, keep a local copy or not, forward to addresses (optionally during a date window), auto-reply with its own date window and frequency — stored as the mailbox's Sieve script |
| Mail viewer | Folders, searchable message previews, previous/next navigation, a mobile reading view, attachments and raw-message downloads; reads are audited and preserve unread flags |
| Mail cleanup | Preview old messages in several or all eligible folders, or selected messages, before moving them to trash; permanently clear trash only with explicit confirmation |
| Queue | Messages waiting for delivery with per-recipient status, retry, delete |
| Audit log | Who changed what and who read whose mail |
| Dashboard | Community Prometheus event counters, native queue total, history with reset/gap warnings, and metric details linking to directory, queue, settings, event logs and current IP blocks |
| Spam filter | Edit native global thresholds, trust and greylisting; create, edit and delete rules, tags, DNSBL servers and file-extension policies; configure DNSBL limits, classifier models/training and Pyzor. The server's AI model tiers are not supported by the panel. |
| Server | Administrators edit native SMTP, JMAP, IMAP, HTTP, retention and connection limits; run confirmed maintenance actions and fixed synthetic diagnostics; inspect event details, current IP blocks and recorded cluster-node leases; unblock a selected IP with confirmation and native rule reload |
| Tasks and reports | Read native background tasks and search-index queues. Reschedule a selected `StoreMaintenance` task or outgoing DMARC/TLS report, with readback of the new time. Delete one selected incoming DMARC/TLS report after exact-summary confirmation and an absence readback. View bounded DMARC/TLS summaries and incoming ARF receipt and expiry times, without exposing bodies or addresses. |
| Appearance | Administrators set the product title, logo text, light/dark primary and accent colours, and upload a browser icon; panel and personal webmail show the same brand, including before sign-in |
| API tokens | Scoped, expiring credentials for the REST API and MCP, with OpenAPI/Swagger documentation and connection examples |

Dashboard counters describe events, not distinct identities. Current IP
blocks come from the native registry and include the reason, creation time and expiry. Unblock
requires the exact displayed address, an unchanged native record and an acknowledged rule
reload. Native writes cannot atomically guard against another writer changing the record.
An unknown removal or reload outcome requires a fresh read and explicit recovery, not an
automatic retry. Logs show native event codes and named details such as accounts, IPs,
recipients, queue IDs and errors. Credentials, message bodies and raw protocol payloads
are withheld. The event log uses the shared pager to load native pages. Search and column
filters apply to the page shown, not the whole retained log. The pager does not show a total
because the native cursor does not provide a matching count.

Data tables share one search field and put sorting and searchable value filters in column
headers. Values selected within a column are alternatives; filters on different columns must
all match. Outside the event log, search, filtering and sorting apply before pagination and
return to the first page. Directory, queue and audit views keep these controls in the URL.
Selection checkboxes and action buttons are not data columns.
Mailbox usage is ordered by its exact used/quota ratio, not absolute bytes; unlimited quotas
sort last in either direction. Mailbox descriptions are stored in Stalwart, editable in
the mailbox overview and visible in the table on every viewport.

Select rows across pages without a total-count cap to export their table values as CSV or run
a bulk action. Mailbox actions use sequential requests of at most 100 ids; this bounds each
request, not the selection. Destructive bulk actions require typing the exact selected count.
Bulk deletion sends the existing single-mailbox delete sequentially for every selected mailbox,
each confirmed by that mailbox's own address, and reports every result and partial failure.
Deletes do not overlap because mailing-list cleanup removes each address by key.
Selection survives pagination, page-size changes and sorting, including browser history
navigation. Changing search or filters clears it. The header checkbox selects or clears only
the current page. Directory and queue tables offer 25, 50, 100, 250 or 500 rows per page;
mail and audit views are bounded at 200. Numbered page buttons and page-size controls stay
outside the table's scroll area. Mailing lists support confirmed deletion; the delivery queue supports confirmed
retry and deletion. Those actions call the existing audited per-item routes with bounded
concurrency and report each result, including partial failures. Audit, dashboard reports and
native spam tables provide export. Spam editors use typed, audited REST operations also exposed
through MCP. Rule and DNSBL expressions retain branch order and are compiled by Stalwart before
a write is accepted. Updates submit changed properties, then verify native readback. Native
registry writes have no optimistic-concurrency token: two edits to the same property can race.
Rule/DNSBL names and types and file extensions cannot be renamed in place. Tag names can change,
but references in rule expressions are not rewritten. Deletion requires confirmation in the UI.
Refreshing Stalwart's native rule catalogue preserves enabled state but may overwrite rules.

Per-recipient cancellation is not available. Retry and explicit whole-message deletion
use the native queue operations.

Sign-in: a local recovery administrator (password hash in a file) and/or single sign-on
through OpenID Connect. The configured group admits SSO sign-in only; new identities get
`observer`. Administrators assign one persistent application role in **Portal users**.

| Role | Allowed |
| --- | --- |
| `observer` | read dashboard, directory, queue and policies; no changes or mail contents |
| `operator` | manage mailboxes, lists, queue, mailbox delivery rules and metadata-only mail cleanup; no mail contents or server policy writes |
| `mail-support` | read dashboard, directory and mailbox contents; no changes |
| `server-admin` | edit global spam policy; read dashboard, directory, queue and policies; no mailbox management or mail contents |
| `admin` | everything, including operator access and appearance |

Every authenticated request resolves the current database grant; role changes and disabling
apply to existing sessions immediately. See [authentication and permissions](docs/authentication.md)
for the route inventory, recovery safeguards and migration requirements.

**Clean up mail** is separate from deleting a mailbox. Operators and administrators can
preview old messages in up to 100 explicit folders and move them to the native trash; choosing individual
messages additionally requires mail-reading permission. Moving to trash does not reduce
quota usage. Clearing trash is permanent and preserves messages still assigned to another
folder. Cleanup excludes Sent, Drafts and Trash from the old-mail shortcut. Old-mail and trash
previews are bounded at 1,000 messages; explicit message selections have no total-count cap.
Execution uses bounded native batches and reports explicit failures and uncertain outcomes.
The old-mail REST/MCP selection is `{kind: "older", folder_ids: [...], before: "..."}`.
“All eligible folders” sends the current explicit folder list, not a wildcard. Each message
is counted once; only its selected source memberships are removed, preserving other folders.
Each changed mailbox state requires a new preview; the server never silently expands a
confirmed selection or automatically retries a potentially completed deletion.

In **API tokens**, select only the permissions a client needs. Permissions unavailable
to your account remain visible but cannot be selected. The server enforces that restriction,
and existing tokens immediately lose any permission revoked from their owner. Save a token
when it is created: the secret is shown only once. The same Bearer token authenticates REST
business requests and MCP. OpenAPI and the self-hosted Swagger UI are linked beside the MCP
example. See [API tokens and clients](docs/api-tokens.md) for connection and security details.

## Mailing-list sender rules

Open a mailing list and use **Who can send to this list**. Administrators can allow
specific account addresses or `*@example.com`, and add exceptions in **Deny**. A deny
entry wins over an allow entry. An empty allowlist blocks every sender. The rule checks
the authenticated account's primary address, not the message's From header or its
SMTP envelope sender. Unauthenticated senders cannot use an authenticated-only list.

Rules cover SMTP and native JMAP webmail submissions, including enabled list and domain
aliases, ordinary `+tag` addresses, and nested lists. Sending to a parent list must satisfy
every restricted descendant's rule. **Internal automatic forwarding does not pass through
this check.** These rules are not an all-delivery access-control mechanism.

The panel stores rules in a native `SieveSystemScript` and attaches them to the RCPT stage;
there is no separate policy file or patched server. Existing compatible RCPT rejection
rules remain in force. Stalwart reloads its settings after a confirmed save, affecting new
SMTP sessions and new webmail submissions; that reload can also activate other previously
saved server settings. Failed or uncertain writes are not retried automatically. Native
configuration drift and unsupported routing produce an error instead of a successful save.
An acknowledged reload with native warnings succeeds and displays their count; consult the
native server log for details. A rejected or malformed reload still fails.

The integration supports the internal directory and default subaddressing, with no
catch-all routing, recipient rewriting, milters or hooks. Existing RCPT scripts must use
the supported read-only Sieve tests and `require`, conditionals, `reject`, `discard` or
`stop`; nested includes and envelope mutations are rejected. Stalwart's native Sieve
runtime can accept a recipient when a script is missing or fails at runtime. The panel
checks saved scripts, attachment and reload responses; it cannot guarantee protection
after an independent native configuration change or runtime failure.

Administrators can edit aliases and nested members without disabling protection. The panel
first activates the combined restrictions for the old and proposed addresses, updates the
list, then activates the final rules. These changes require server-settings and server-action
permissions as well as directory management. Ordinary member edits with unchanged restriction
coverage need only directory management. Creating or deleting a list is rejected if it would
change protected coverage; create an empty list first, then add its nested members.

An interrupted or uncertain topology change can leave the stricter combined rules active.
The panel reports the configuration mismatch and does not automatically relax protection or
retry the directory write. An administrator must reconcile that state in Stalwart. Other
directory synchronizers must not change protected list topology outside this workflow.

Reading rules requires directory-read permission. Saving requires directory-management,
server-settings management and server-action permissions, and is audited. API clients use
`GET` and `PUT /api/v1/lists/{id}/admission`; PUT includes the revision returned by GET and
`confirm: true`. A stale revision requires a fresh read.

## Native server settings

Only `admin` can read or edit native server settings, run maintenance actions and diagnostics,
or read native logs, including through explicitly scoped API tokens. Existing tokens gain no
server permissions. Every server read and action is audited. Durations and rate periods use milliseconds; optional values can be cleared,
while omitted fields stay unchanged. Retention schedules are never replaced.

Telemetry readback lists native tracer sources with their enable flag and event level, the
per-event tracing overrides, and the Prometheus registration with the panel's observed scrape.
Tracer enable, tracer level and per-event levels are editable and verified by native readback.
Prometheus exposure is read-only: the panel does not create an unauthenticated endpoint or
handle its native credentials. TLS readback shows stored certificate issuer, subject alternative
names and validity dates plus ACME provider identity and renewal settings. Certificate and key
bytes, ACME URLs, account data and credentials are never requested; registry presence is not a
live handshake or proof of activation.

Registry values may be native defaults: a readable singleton does not prove explicit
configuration or runtime activation. A save acknowledgement plus matching readback means
stored, with reload pending (or restart pending for the system connection limit). Reload is a
separate confirmed action, not part of saving. The panel does not restart the server process.
Failures after a write or while recording its audit may leave the write saved; re-read before
retrying. Listeners and TLS are read-only native registry
projections, not an inventory of live sockets. Certificates and keys are never returned.

SMTP editors change only positive numeric fallback values. Conditional expressions and their
branch order are preserved. Replacing a nonliteral fallback requires explicit per-field consent.
Native `threadPoolSize` has no runtime consumer in the supported version and is not exposed as
an editable control. Retention changes may cause native background jobs to delete expired data
after activation. Native registry writes have no compare-and-swap token; concurrent edits to
the same property can overwrite each other.

Server → Domains lists native domains and DKIM signature metadata, never private keys.
Starmin creates domains with the native `enable` flag off and with manual DNS, certificate and
DKIM management. Administrators can edit descriptions or set the flag. Starmin reads the saved
values back; it does not use them to infer whether Stalwart accepts mail or allows sign-in.
For an existing automatic DKIM policy, administrators can set the RSA size for new keys.
Saving the size does not confirm key rotation, signing, or DNS publication.

Maintenance actions are a fixed, create-only native allowlist: settings, TLS certificate,
lookup-store and blocked-IP reloads; cache and negative-cache invalidation; delivery-queue
pause and resume. Queue actions affect real delivery. An acknowledgement does not prove
runtime state, and the panel never retries an uncertain mutation automatically.

Diagnostics accept only fixed basic-spam, GTUBE and DMARC fixtures. They do not read mailboxes,
send mail or train the classifier. Configured native DNS, Pyzor and LLM integrations may
process synthetic data. Arbitrary messages, addresses and network targets are not accepted.
Results contain approved scores, counts and authentication outcomes, never raw MIME or identities.

Native logs require a configured file tracer. Each page contains at most 100 entries: time,
level and allowlisted event metadata only. Search and table filters apply to the current page.
Dashboard event details filter the retained native log before taking the most recent matches.
Counters can cover a different period than the retained log.
Unavailable or malformed native logs produce an error, not an empty success. Native cursor
limitations are reported explicitly; log rotation can invalidate a cursor, so return to the
newest entries when necessary.

The native server-settings regression is
`cargo test native_server_settings_save_readback_reload_and_restore -- --ignored`.
Run only on an owned disposable instance of the pinned Stalwart image on an isolated network, with
`STARMIN_NATIVE_SERVER_EXCLUSIVE=1`, `STARMIN_NATIVE_SERVER_URL`,
`STARMIN_NATIVE_SERVER_PASSWORD_FILE`, `DATABASE_URL` and `STARMIN_TEST_REQUIRE_DB=1`.
It seeds non-default values, verifies native readback and unexposed-property preservation,
reloads explicitly and restores the fixture baseline. Never point it at a shared server.

## Branding

Branding is persisted in the panel database, not in mail-server settings. Its read-only
document and normalized favicon are public so the sign-in page can display the same brand.
Only administrators may change it, with CSRF protection and an audit record for each change.
Names and colours are saved together; favicon upload/removal saves immediately and separately.
Reset restores the built-in names and palettes and removes the custom icon.

Uploads must be complete PNG or ICO images, 16–512 pixels per side and at most 64 KiB.
The backend decodes with allocation/dimension limits, re-encodes pixels to a canonical PNG,
and serves it with `nosniff`. SVG and HTML uploads are never accepted. Theme values are
strict six-digit hexadecimal colours; primary colours must preserve readable link/focus
contrast in both modes. Filled controls choose a contrasting text colour automatically.
The header's colour-mode menu selects system, light or dark mode for the current browser.

## Architecture

```text
admin browser ──> starmin :8080 (AdminState) ──> Stalwart JMAP API (/jmap/)
                │                       ├─ management: x:Account, x:MailingList, x:QueuedMessage, x:Domain
                │                       └─ on behalf of a mailbox (impersonation): Mail, SieveScript
                ├──> Stalwart Prometheus endpoint (/metrics/prometheus): the metrics dashboard
                 └──> PostgreSQL: operator identities, sessions, pending SSO sign-ins, audit log, metrics samples, branding
```

The same process binds a second listener, `:8081`, with a separate personal SPA, router and
`UserState`. It uses only that user's native OAuth bearer token and fixed personal primary
JMAP accounts. No service password or administrator client is reachable through user state.
Both sockets bind before either accepts requests and shut down together. HTTP separation
inside one process is not process-level compromise isolation.

Starmin keeps no copy of the directory: Stalwart is the only source of truth. Its service
account needs the admin role; mailbox access uses Stalwart impersonation
(`<mailbox>%<service account>`).

| Directory | Contents |
| --- | --- |
| `backend/` | Rust server: API, authentication, audit log; serves the built UI |
| `web/` | React single-page app (Vite, TanStack Router/Query, shadcn/ui), English and Russian |
| `deploy/` | Example Docker Compose deployment next to Stalwart |

## Configuration

Settings come from `backend/config/default.toml`; every key can be overridden with an
environment variable `STARMIN__<SECTION>__<KEY>` (for example `STARMIN__STALWART__BASE_URL`).
Secrets are passed only as file paths (`*_file`).

| Key | Meaning |
| --- | --- |
| `server.admin.bind`, `server.user.bind` | Independent listeners, default ports 8080 and 8081 |
| `server.admin.public_origin`, `server.user.public_origin` | Distinct external HTTPS origins (HTTP localhost for development); callbacks and host checks use these exact origins |
| `server.admin.static_dir`, `server.user.static_dir` | Separate SPA output roots; empty disables that surface's static serving |
| `server.admin.trusted_proxies`, `server.user.trusted_proxies` | Exact reverse proxies whose client-address header is trusted by that surface |
| `user.upstream.base_url`, `user.upstream.connect_to` | Verified HTTPS native JMAP origin and optional connection override, without service credentials; the override does not bypass TLS hostname checks |
| `user.auth.*` | Native public OIDC client, encrypted-session file key and bounded session lifetimes; absent means user sign-in is unavailable |
| `database.*` | PostgreSQL connection; `password_file` |
| `stalwart.base_url` | Stalwart URL; TLS is verified against its host name |
| `stalwart.connect_to` | Optional `ip:port` to connect to instead of resolving the host |
| `stalwart.username`, `stalwart.password_file` | Service account |
| `stalwart.metrics.url` | Prometheus endpoint; defaults to `<stalwart.base_url>/metrics/prometheus` |
| `stalwart.metrics.username`, `stalwart.metrics.password_file` | Basic auth for the metrics endpoint (set both or neither) |
| `stalwart.metrics.scrape_interval_seconds` | Sampling cadence in seconds (5–86,400) |
| `stalwart.metrics.history_days` | How long the panel keeps its own samples (1–365 days) |
| `auth.local_admin.username`, `auth.local_admin.password_hash_file` | Local administrator; create the hash with `starmin hash-password` |
| `auth.oidc.*` | Issuer, client and groups claim; no role mapping |
| `auth.oidc.allowed_group` | Exact admission group (also `STARMIN__AUTH__OIDC__ALLOWED_GROUP`); never grants elevated roles |
| `error_reporting.dsn_file` | Optional Sentry-compatible project DSN file for GlitchTip error reporting |

### Optional error reporting

Set `STARMIN__ERROR_REPORTING__DSN_FILE` to the path of a server-side file containing
your project's DSN. HTTPS and numeric loopback HTTP are accepted by default. Leave
the file setting unset to disable reporting. An unreadable or invalid file also
disables reporting.

When a mesh sidecar supplies mutual TLS, set `STARMIN__ERROR_REPORTING__MESH_ORIGIN`
to the receiver's exact HTTP origin with a DNS name, such as
`http://receiver.example.org:8000`. The DSN must match this origin. An invalid
origin disables reporting.

Both HTTP listeners share one reporter. It sends only the stable API codes `internal`
and `stalwart.unavailable` with envelope metadata. It does not send caught error text,
request data, mail, logs or traces. Delivery is best effort: requests never wait for it,
and the bounded queue drops new reports when full. The worker attempts at most one send
every five seconds, with a two-second timeout including DNS and no retries or redirects.

## Development

CI keeps SonarQube and Trivy scans advisory and runs two advisory product test
lanes: `test:backend` executes the Rust suite against scratch PostgreSQL and
`test:frontend` executes the web unit tests. The required producers build the binary
and both SPAs independently of diagnostics. The advisory `native:acceptance` job
consumes the exact pipeline binary, both SPAs and their source-SHA manifests, and
runs its own desktop and narrow-viewport browser checks. API schema emission and
the public-source check live in those producing jobs. CI Catalog includes omit
`ref` and use the catalog project's default branch.

A protected default-branch push resolves one release candidate and builds the
Starmin image against its exact version contract. Candidate image tags include that
version, so a branch and merge-request pipeline for the same commit cannot reuse
an image carrying a different snapshot version. Stalwart is a separately pinned,
unmodified official image described by `deploy/stalwart/source.json`; this pipeline
does not build or publish it.

The single manual `public:publish` action publishes a stable GitHub source
snapshot after the required image build. Select `patch`, `minor` or `major`
through its `release_bump` job input; the first publication uses the configured
initial version. Prepare its notes under `Unreleased` or the exact version in
`CHANGELOG.md`; that section becomes the GitHub Release description.
The publisher verifies the source SHA, repository authority
and public history. It excludes private CI configuration and policy from the
snapshot. Candidate images retain their RC versions. Diagnostics are advisory;
branch, merge-request and tag pushes create no second pipeline. This pipeline
does not deploy a runtime.

The runtime image uses a digest-pinned distroless Debian 13 C/C++ base, with
glibc, libgcc and the operating system's CA bundle. It runs as UID/GID
`10001:10001`; no shell, package manager or administrative utilities are needed
at runtime. The executable entrypoint and executable healthcheck are unchanged.
Base updates require both a full-image security scan and runtime verification;
the base-image scan alone does not validate the built application's image.

Native HTTPS clients use the operating system's certificate roots and retain certificate
and hostname verification. An isolated fixture can supply its own CA bundle through
`SSL_CERT_FILE`; it must unset `SSL_CERT_DIR` so no other trust directory is inherited.
No certificate-verification bypass is provided.

```sh
make check        # public-source policy, backend checks, web typecheck/lint/tests and both SPA builds
make openapi      # regenerate both API schemas and their separate web clients
```

`make native-check` runs the canonical isolated Stalwart fixture against exact CI artifacts
(the binary and both SPA builds). See `deploy/native-check.mjs` for the required artifact
paths and source-SHA manifests. It generates private credentials and a local CA, uses an
internal capture-only SMTP sink, runs Playwright on desktop and a narrow viewport, and
removes its own containers and volumes afterward.

The upstream source revision, release version and official fixture image are pinned together
in [`deploy/stalwart/source.json`](deploy/stalwart/source.json). The fixture validates this
provenance before use and requires the image's OCI revision to match the pinned source.

The administration scenarios use real local-administrator form sign-in in English and
Russian. They cover mailbox and mailing-list changes, confirmed deletion, audited mail
reads and downloads without flag changes, managed delivery rules with native Sieve
readback, and queue deletion and retry. The personal
scenarios continue to authenticate through native OAuth; administrator credentials are
not a substitute for those grants. Browser traces, videos and automatic screenshots are
disabled to keep credential forms out of diagnostics.

With Vite, set the backend's public origins to the browser origins before starting it from
the `backend` directory (with the database/upstream settings described above):

```sh
STARMIN__SERVER__ADMIN__PUBLIC_ORIGIN=http://localhost:5173 \
STARMIN__SERVER__USER__PUBLIC_ORIGIN=http://localhost:5174 \
cargo run -- serve
```

Run `npm ci` in `web`, then `npm run dev -- --mode admin` or
`npm run dev -- --mode user`. The fixed browser ports are 5173 and 5174. Their `/api/v1/`
proxies connect to backend ports 8080 and 8081 without rewriting Host or Origin. Point
`STARMIN_API` at a different backend connection address if needed; it is not the public
browser origin. Register personal OAuth callbacks with the exact browser origin. Do not
relax production origin checks or rewrite an untrusted Origin to bypass them.

The single-listener `server.bind/public_origin/static_dir/trusted_proxies` configuration is
replaced, not aliased: migrate every caller and environment override to `server.admin.*`,
then configure `server.user.*` separately. Images contain `web/admin` and `web/user`.
The personal SPA sign-in path is `/sign-in`; native Stalwart owns `/login`, `/auth/`,
`/.well-known/`, `/jmap/`, `/dav/`, `/account/` and exact `/api`. A reverse proxy must route
Starmin's `/api/v1/` specifically before native `/api` or the personal SPA.

To mount the built admin SPA under `/admin/`, set `STARMIN__SERVER__ADMIN_BASE_PATH=/admin`.
Keep `server.admin.public_origin` pathless. Route `/admin` and `/admin/` descendants
to the admin listener without stripping the prefix, and register
`https://admin.example.com/admin/api/v1/auth/sso/callback` with the identity provider.
The deployment health probe and API clients must also use the prefix. There is no
root admin API with this setting; the personal listener keeps its existing URLs.

## License

[GNU AGPL-3.0](LICENSE).
