# Authentication and access boundaries

## Personal users and listeners

The admin listener and personal listener have separate routers, state, SPA roots and session
tables. Personal native OAuth is independent of the operator admission group and recovery
password. A cookie copied between the surfaces is not authority. The user API never mounts
directory management, administrative policies, audit browsing, queue or operator grants.
Personal handlers receive no service credential or impersonation client.

The personal SPA uses `/sign-in`, leaving native Stalwart's `/login` and `/auth/` paths to
Stalwart. On a shared HTTPS origin, route `/starmin` and `/starmin/…` to the admin listener
with `server.admin_base_path = "/starmin"`, and route the personal SPA and `/api/v1/` to the
personal listener. Apply the admin network policy before routing that prefix. Paths do not
isolate trusted scripts on the same origin. Do not serve third-party applications or active
content from messages on that origin. Authenticated requests still use distinct host-bound
cookies, session records and CSRF values. Host/Origin checks do not trust forwarded host
headers. See [personal webmail](webmail.md) for native OAuth and acceptance requirements.

## Operator identities

An application user is keyed by the exact configured OIDC issuer URL and the nonempty
userinfo `sub`. Matching usernames or subjects from different issuers never merge users.
The reserved issuer `urn:starmin:local` and the configured local login identify the recovery
administrator. Only http(s) issuers can be configured for OIDC.

SSO requires the exact `auth.oidc.allowed_group` in an array of string claims at
`auth.oidc.groups_claim`. Missing, malformed or unmatched claims deny sign-in, including
for known users. Other groups never assign roles. First sign-in creates an `observer`;
later sign-ins refresh login/display name without replacing role or disabled status.
PKCE, host-bound per-flow browser-binding cookies, expiration and single-use state remain
required. A consumed callback cannot be replayed.

Sessions store only a hashed token, user foreign key, CSRF token and timestamps. Every
authenticated request joins the session to the current enabled user. A disabled user cannot
re-enter through SSO or use an existing cookie. Every browser-session non-read request,
including logout and grant updates, requires `X-CSRF-Token` from `/auth/me`.
Scoped Bearer tokens authenticate business routes without a browser cookie or CSRF token;
each request resolves the owner's enabled status and current role, intersected with the
token's scopes. Authentication and token management remain browser-only.

## Recovery and upgrades

Migration `0005_users.sql` invalidates old sessions and pending sign-ins. It does not infer
issuer/subject mappings from the former session snapshots. Existing password files, secrets
and branding migration checksums are unchanged. Replace `auth.oidc.role_groups` entirely
with `auth.oidc.allowed_group`; old mapping configuration is rejected.

Keep the configured local recovery sign-in available when bootstrapping: startup seeds its
enabled `admin` identity. Startup reconciles all local identities against the current
configuration under the same grant lock: changing the login removes the previous identity
and its sessions; removing local authentication removes every local identity and session.
These changes are audited and never modify SSO identities or their assigned roles.
Sign in locally, then assign SSO users their intended
roles in **Portal users** after their first observer sign-in. Choose **Assign role**, review
the server-provided permissions and save. Refresh the list if a new user has just signed in.
An SSO-only fresh installation has no
elevated identity until a local recovery administrator is configured and seeded.

Administrators cannot demote or disable themselves, change any local recovery grant, or
remove the last enabled administrator (including recovery accounts). Grant changes are
audited. A transaction locks one persistent singleton row, revalidates the acting admin,
then checks and changes the target; concurrent changes to different targets serialize.
The recovery invariant is also a database constraint.

An old image cannot run against the version-5 session schema. Before upgrading, take a
database snapshot and verify its restoration. A rollback needs both the matching old image
and its database snapshot, not an image-only rollback; stop panel writes during that window.

## Route capability inventory

Paths below are relative to `/api/v1`. Capability decisions come only from the static role
matrix in `backend/src/auth/mod.rs`; `/auth/me` exposes flags from that same matrix.
No panel role changes a Stalwart service-account grant.

| Operations | Required capability |
| --- | --- |
| GET `/health`, `/auth/config`; POST `/auth/login`; GET `/auth/sso/start`, `/auth/sso/callback` | Public authentication/readiness boundary |
| GET `/branding`, `/branding/favicon` | Public read-only sign-in appearance |
| GET `/auth/me`; POST `/auth/logout` | Current enabled identity; logout also requires CSRF and is audited |
| GET `/domains`, `/accounts`, `/accounts/facets`, `/accounts/{id}`, `/lists`, `/lists/facets`, `/lists/{id}` | `ViewDirectory` |
| POST `/accounts`, `/accounts/bulk`; PATCH and DELETE `/accounts/{id}`; PUT `/accounts/{id}/password`, `/accounts/{id}/lock`; POST `/lists`; PATCH and DELETE `/lists/{id}` | `ManageDirectory` |
| GET `/lists/{id}/admission` | `ViewDirectory` |
| PUT `/lists/{id}/admission` | `ManageDirectory`, `ManageServer` and `RunServerActions`; explicit confirmation, CSRF and audit |
| GET `/accounts/{id}/rules` | `ViewRules` |
| PUT and DELETE `/accounts/{id}/rules` | `ManageRules` (mailbox delivery rules, not global server policy) |
| GET `/accounts/{id}/mailboxes` | `ReadMail` or `ManageMail`; audited folder metadata only |
| GET `/accounts/{id}/messages`, `/accounts/{id}/messages/{message_id}`, `/accounts/{id}/messages/{message_id}/raw`, `/accounts/{id}/attachments/{blob_id}` | `ReadMail`; each read is audited |
| POST `/accounts/{id}/mail-cleanup/preview`, `/accounts/{id}/mail-cleanup/execute` | `ManageMail`; selecting individual IDs additionally requires `ReadMail`; audited metadata preview and bounded cleanup |
| GET `/queue`, `/queue/facets`, `/queue/{id}` | `ViewQueue` |
| POST `/queue/{id}/retry`; DELETE `/queue/{id}` | `ManageQueue` |
| GET `/metrics/overview`, `/metrics/series`, `/metrics/reports/{kind}` | `ViewMetrics` |
| GET `/spam/settings`, `/spam/rules`, `/spam/tags`, `/spam/dnsbl`, `/spam/file-extensions`, `/spam/classifier`, `/spam/pyzor`, `/spam/llm` | `ViewSpam` |
| PUT `/spam/settings`; POST `/spam/rules`, `/spam/tags`, `/spam/dnsbl/servers`, `/spam/file-extensions` | `ManageSpam`; browser writes require CSRF; all writes are audited |
| PATCH and DELETE `/spam/rules/{id}`, `/spam/tags/{id}`, `/spam/dnsbl/servers/{id}`, `/spam/file-extensions/{id}` | `ManageSpam`; browser writes require CSRF; all writes are audited |
| PATCH `/spam/dnsbl/settings`, `/spam/classifier`, `/spam/pyzor` | `ManageSpam`; browser writes require CSRF; all writes are audited |
| GET `/server/settings`, `/server/logs`, `/server/cluster`, `/server/blocked-ips` | `ViewServer`; admin only, audited |
| POST `/server/blocked-ips/{id}/unblock` | `ManageServer` and `RunServerActions`; admin only, exact address confirmation, CSRF and audit |
| PATCH `/server/settings` | `ManageServer`; admin only, one singleton, CSRF and audit |
| POST `/server/actions` | `RunServerActions`; admin only, explicit confirmation, CSRF and audit |
| POST `/server/diagnostics` | `RunDiagnostics`; admin only, predefined synthetic probes, CSRF and audit |
| GET `/audit`, `/audit/facets` | `ViewAudit` |
| GET `/branding/settings`; PUT `/branding`, `/branding/reset`; PUT and DELETE `/branding/favicon` | `ManageBranding` |
| GET `/users`; PATCH `/users/{id}` | `ManageUsers`; browser updates require CSRF; all updates are audited |

Server logs request one bounded native page and filter its event prefix locally. Entries include
native event codes and decoded operational details, including accounts, addresses, IPs, paths and
errors. The decoder permits named operational fields only; payload and unknown fields are omitted.
Values containing credential indicators, assignments, authorization schemes or URLs are omitted
rather than repaired, except for a small exact list of credential-free status phrases such as
`Invalid credentials` and `Token expired`. Nested causes retain their validated event code under
`causedBy`, with child keys prefixed by `causedBy.`; their descriptions are not returned.
For authentication events and their nested causes, `details` and `result` are omitted and
`reason` is limited to known status messages: native authentication can place opaque credentials
in details or move details into a reason. The same restriction applies when the root event is invalid
and to authentication causes within other events.
An unsafe array item discards all details for that entry. Malformed or oversized details are omitted, with `details_omitted` set;
missing or empty native details produce an empty list. Limits are 16 KiB per native detail string,
1 KiB per value, 64 items and four nesting levels. Native multiline continuation lines are not read.

Blocked IP removal reads and compares the native record before one destroy request, verifies
registry absence and requests `ReloadBlockedIps`. Native registry writes do not provide a
compare-and-swap guard, so another writer can change a record between the comparison and
destroy. A destroy outcome can be unknown; a confirmed removal can also have an unconfirmed
reload. Audit logging happens after the operation and may fail after removal. In each case,
inspect the registry and runtime enforcement before retrying; an absent registry entry alone
does not confirm that enforcement reloaded.
The Stalwart service identity needs `sysBlockedIpQuery`, `sysBlockedIpGet`,
`sysBlockedIpDestroy` and `actionReloadBlockedIps` for these operations.
It needs `sysClusterNodeGet` for the recorded cluster-node lease inventory; that read
does not query live nodes or probe peer reachability.

`server-admin` does not manage mailboxes, lists, queue or mailbox delivery rules and cannot
read mail or administer appearance/users or native server settings. Native server settings
use separate admin-only capabilities and must not be confused with mailbox Sieve rules.
`observer` has only directory, metrics, queue and policy reads. `mail-support` has only
directory, metrics and audited mail reads. `operator` adds directory, queue and mailbox
rule management and metadata-only mail cleanup, but cannot read mail or write global spam policy.
Only `admin` has audit, appearance/user administration and every other capability.
Audit records can contain mail subjects and change details, so non-administrator roles
cannot browse them even when allowed to perform particular audited actions.

`GET /users` returns an authenticated administrator-only user list, issuer/subject coordinates
to distinguish identities with the same login, and a server-generated role catalogue
including each role's capabilities from the canonical matrix.
Anonymous authentication configuration and `/auth/me` never expose issuer/subject.
The Portal users UI distinguishes SSO and protected local recovery identities, translates
role names, and previews the selected role's permissions. Technical identity coordinates
are available in the editing dialog. It uses shared search, sorting and value-list filters; action controls
are not data columns. All grants have English and Russian labels and descriptions.
