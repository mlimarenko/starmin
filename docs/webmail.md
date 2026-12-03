# Personal webmail contract

## Authentication prerequisites

The pilot uses Stalwart's native OIDC issuer and existing non-privileged mailbox principals.
Configure native HTTPS discovery, signing/JWKS and login; register an authenticated public
client with authorization-code/refresh grants, S256 and the exact personal callback
`https://webmail.example.com/api/v1/auth/sso/callback`. Anonymous registration need not be
enabled. The client requests OpenID, offline access and native mail/contacts/calendar scopes.

An external issuer is a readiness option only when Stalwart demonstrably accepts its user
access tokens. An operator-group claim, email claim or Starmin recovery password never
grants mailbox authority. No directory migration or automatic principal provisioning is
part of this client. Unconfigured authentication is intentionally unavailable.

Keep the 32-byte raw AEAD key in an owner-only regular file outside PostgreSQL. Back up the
database and matching key together. Restoring a database without its key cannot recover
credentials; removing local ciphertext does not revoke an already stolen upstream token.
The browser receives only separate host-bound session cookies and a user CSRF value.
Logout authenticates the local encrypted session and CSRF value, audits credential erasure
and clears the cookie without requiring an available upstream server.

## Native boundary

Calendar, event and event-window timezones must be identifiers from the same IANA
database as the pinned native server (chrono-tz 0.10.4). Unknown identifiers are rejected
before native requests with `calendar.invalid`; calendar writes never rely on native
handling to reject a name. Native UTC readback may use `Etc/UTC`. Local date-times,
recurrence expansion and all-day calendar arithmetic remain native responsibilities.

The native version is pinned in [`deploy/stalwart/source.json`](../deploy/stalwart/source.json).
The personal client fixes personal primary
accounts, rejects administrative JMAP methods, requires verified HTTPS, validates upstream
URLs against its configured origin and disables redirects. The personal client does not rely
on OAuth scopes to attenuate an account's role. Resource identifiers and blobs must be resolved
through the authenticated personal account, never an administrator-selected mailbox.

The administrative support reader remains audited and read-only; it is not the user
authentication path. User mutations carry a user audit actor, not an invented operator.
Submission must not be automatically retried after a timeout or post-dispatch audit error.
On the pinned native version, a created submission's original `undoStatus: pending`
confirms queue admission, not recipient delivery. Partial recipient refusal does not
make an admitted submission retryable. An original `final` response is not send success:
Starmin retains its native submission ID, then performs one bounded readback. Only an
exact submission/email/account match with complete envelope recipient coverage (including
Bcc) and final rejection of every recipient proves prequeue refusal. That terminal
operation retains its result and releases the draft for an explicit corrected send with
a new operation key; it is not filed in Sent and the draft is not deleted.
Missing, contradictory, mixed or unavailable readback leaves the operation pending with
its known native ID and the draft locked. A later final delivery state alone never proves
prequeue rejection. Operation inspection reads the recorded result only: it neither
dispatches nor polls native submission, and unknown outcomes are never retried silently.

## Feature matrix

The candidate is under integration validation. A row is not delivered merely because its
route compiles or a mock test passes; native roundtrip and rendered behavior are required.

Composition supports plain text and a candidate rich editor with bold, italic, lists and safe
links. Rich messages carry separate native `text/plain` and `text/html` alternatives; their
combined decoded body is bounded at 1 MiB. Opening a supported native rich draft does not
normalize its HTML or trigger autosave. Editing only recipients or the subject preserves the
original HTML; an explicit body edit updates HTML and its plain alternative. Unsupported editor
markup remains read-only until the owner confirms conversion to plain text. The conversion
derives text from the current HTML, not an empty or stale native plain alternative.

Draft restoration supports regular and inline/CID attachments with complete required MIME metadata.
Native filenames are optional: unnamed parts stay unnamed in outgoing MIME; their UI label is
not a replacement filename.
It refuses incomplete, truncated, encoding-problem, multiple-body or exotic structures,
invalid attachment names or Content-IDs and duplicate Content-IDs.
It does not discard
parts to make a draft editable. Native message bodies remain immutable: draft replacement creates
the new message before deleting the old one, under the existing lock and native snapshot guard.
Rich composition requires its own native roundtrip, rendered acceptance and publication.

The folder tree renders the
native mailbox hierarchy: a child is nested under its native parent, a new folder is created
under an explicit parent choice (top level or a named folder), and a rename keeps the existing
parent. A broken
native parent graph does not hide mail: a folder whose parent is missing or part of a parent
cycle is shown as a detached root rather than silently dropped or given an invented ancestry.
System folders use translated role labels; custom folder names and all native IDs stay unchanged.
On desktop, the folder and message-list dividers can be dragged or focused and resized with
the arrow keys. Double-clicking a divider restores its default position. Panel sizes are
remembered in browser storage, not in the mailbox; unavailable storage does not prevent reading.
On smaller screens the list and reader are separate views, without resize handles.
Frequently used message actions have accessible names and icon tooltips. Move, copy,
conversation view, spam and permanent deletion live in the additional-actions menu; permanent
deletion still requires confirmation. External images load only after an explicit choice and
retain the warning that loading them can disclose a read to the sender.
Forwarding is a candidate native workflow: the owner's original text, HTML and supported
attachments are copied into a new message with blank recipients and Bcc, without reply-thread
headers. Each attachment is validated against its owned source or previous draft, or a recent
owned upload. Every successful save returns the replacement draft's canonical attachment IDs;
the editor adopts them and clears the transient forward-source binding. Deleting the original
before the first save fails explicitly; once saved, replacements and sending use the draft's
own parts. Converting rich HTML to plain text requires consent and keeps inline images as file
attachments. Inline images are not rendered inside the editor; their unsupported HTML stays in
the read-only preview until conversion. This workflow still requires native acceptance and
publication.

Calendar transfer is implemented in the candidate and requires native acceptance and publication.
Contact transfer has native acceptance and publication proof. Unsupported native drafts are rejected rather
than flattened. The automatic native fixture provisions HTTPS OIDC/JWKS, a registered public
client, two fixture principals and capture-only SMTP routing. The native CI gate exercises
authenticated browser mail, contacts, calendar and scheduling against the supplied pipeline
artifacts. A passing gate proves those scenarios, not every feature of a desktop mail client.

New contacts receive a stable UUID UID before native creation unless the caller supplies
one. Creation succeeds only after readback confirms that exact persisted UID and contact
identity. Updates do not replace it. A failed post-create confirmation requires inspecting
contacts before retrying; the application does not automatically resend the create. Existing
native contacts without UIDs remain unchanged and cannot be exported safely.

The contact editor preserves native metadata and entry IDs. It rejects edits that replace
multiple unmatched email or phone values at once, because its simplified form cannot
identify those entries unambiguously. Change one existing value at a time or use a native
editor; a rejected edit does not overwrite the contact.

vCard import requires an explicit destination address book and confirmation. It frames at
most 100 cards from a UTF-8 file of at most 1 MiB; Stalwart decodes their properties. The client
stores the complete native JSContact objects rather than reconstructing cards from the form's
display fields. Each result is reported separately. Existing contacts are not overwritten;
unknown outcomes require checking the native book before another import, never an automatic
mutation retry.

Export downloads one contact as native vCard, not an export of the table's display values.
Bearer-authenticated CardDAV discovery is confined to the session-bound personal principal
and its own home. The client checks native UID correspondence and rejects ambiguous matches,
malformed or foreign hrefs, incomplete responses and excessive results. Lookup is bounded at
100 own address books; downloaded vCards are bounded at 1 MiB. Native output can normalize
the source vCard representation and version: byte-for-byte preservation of the uploaded file
is not promised. Whole-address-book export is not provided. No CardDAV path, shared-account
selector or administrative credential is supplied by the browser.

Export requires a nonempty native UID to bind the CardDAV representation to the requested
contact. UID-less cards remain in the address book, but export returns
`409 contact.export_uid_missing` with a localized explanation, not a native-outage error.
Export never assigns a UID or otherwise changes the card to make it exportable.

### Calendar transfer

iCalendar import requires a writable destination calendar and explicit confirmation. A UTF-8
file is limited to 1 MiB and one VEVENT series, including its native timezone, recurrence and
alarm metadata. A UTF-8 byte-order mark is removed before native parsing. Stalwart decodes the
complete event with `CalendarEvent/parse`; the client does not rebuild it from the editor's
display fields. An existing UID in the destination is reported as `alreadyImported`, without
overwriting the event. Native scheduling messages are disabled for import. Unknown outcomes
must be checked in the calendar before another import; mutations are not automatically retried.

Ordinary file import rejects iTIP REQUEST, REPLY and CANCEL envelopes. Incoming invitations
are imported separately from a `text/calendar` part resolved through the caller's own message.
This path accepts only REQUEST, requires a matching native attendee identity which is not
the organizer, and downloads at most 1 MiB regardless of the advertised part size. Importing
does not send an RSVP; the existing calendar controls submit replies separately. Native
scheduling, not file import, handles invitation updates, replies and cancellations.

Export downloads one native iCalendar event through bearer-authenticated CalDAV GET. Discovery
is confined to the caller's own home and at most 100 calendars; the download is bounded at
1 MiB. Native UID and JMAP state are checked before returning the unmodified downloaded bytes.
UID-less events, ambiguous matches, changed state, foreign hrefs and shared-home-only events
are rejected with explicit errors. This does not export a whole calendar or support shared-home
export. The server may normalize an imported file, so source-file byte equality is not promised.

Transfer still requires exact-candidate native API and rendered acceptance before publication.
The fixture's direct native DST and REQUEST/CANCEL protocol checks are not, by themselves,
proof of the client's import/export routes.

The automatic native fixture also proves the pinned server's task protocol, which the client
does not yet wrap ([`deploy/fixture/calendar-tasks.mjs`](../deploy/fixture/calendar-tasks.mjs)).
One well-formed `VCALENDAR`/`VTODO`
upload with a UTC due date parses into exactly one `@type: "Task"` entry whose nine properties
are `@type`, `uid`, `title`, `due`, `timeZone`, `updated`, `progress`, `percentComplete`, and the
singular `recurrenceRule` (`frequency` and `count` only). This fixed input has the `Etc/UTC`
time zone and no `iCalendar` helper object. The complete parsed object is set back through
`CalendarEvent/set`; readback preserves its UID, title, due date, time zone, progress,
percentage and recurrence. The server stamps `updated` on create rather than preserving the
uploaded DTSTAMP. The task is denied to a second principal for both get and destroy, and
finally destroyed by its owner without replaying an unconfirmed mutation. This is a bounded
fixture protocol proof, not a client feature: no Task REST route,
OpenAPI schema, UI or local storage exists, and the fixture models neither task invitations
nor unsupported scheduling extensions.

Contact search and autocomplete match every case-insensitive query word against names,
email addresses, phone numbers and organizations. They read the user's current native cards
without a persistent index: the pinned server's text index omits unstructured full names.
A request is limited to 10,000 cards and 100 native pages; exceeding either bound or changing
the native snapshot returns an error rather than incomplete results. Ordinary listing uses
native pagination, and search pages contain at most 200 results sorted by full name and ID.

| Feature family | Core candidate / boundary |
| --- | --- |
| Native personal login and sessions | Separate verified OAuth, encrypted token retention, own primary accounts; corporate transparent SSO is not assumed |
| Reading, folders, search and threads | Personal-account native mail; support reader remains separate; the personal folder tree follows native parent links and surfaces a broken parent graph as detached roots |
| Flags, folder/mail mutations and bulk actions | Native changes with rights/ownership checks and per-result failure reporting |
| Compose, reply/all, forward, Bcc and attachments | MIME correctness, allowed sender identities, server drafts and bounded blobs require native tests |
| Sending and sent filing | Native submission; uncertain outcome requires reconciliation, never blind resend |
| Contacts, addressbooks and autocomplete | Native JSContact; vCard and groups exposed only after exact-contract proof |
| Calendars, views, timezones and recurrence | Native JSCalendar; all-day, DST, alerts and exceptions require native tests |
| Invitations and RSVP | Native scheduling; no second manual delivery or organizer impersonation |
| Preferences and personal Sieve | Native-owned identity/rule data; foreign scripts protected; only UI preferences local |
| Branding and appearance | The panel's public branding document (product name, logo text, light/dark colours, favicon) styles the webmail shell and its sign-in page through the same read-only public route on the personal listener; interface language follows the browser until explicitly chosen (`auto` is the stored default), colour mode follows the system and both can be switched from the header, persisted with the other UI preferences |
| Offline/PWA | Deferred; encrypted cache, conflicts and logout erasure need a separate design |
| OpenPGP/S/MIME | Deferred; browser key custody and signed/encrypted MIME verification |
| Tasks/VTODO | Native JSCalendar `Task` protocol proven by the fixture; the client exposes no Task API or UI yet |
| Multiple accounts/unified inbox/delegation | Deferred; separate grants and ACL-aware resources, not weakened primary-account confinement |
| Advanced filters/scheduling/receipts | Deferred behind native contract and race-safety proof |
| Extensions/RSS/news/chat/desktop integration | Outside this webmail scope |

## Release gates

Once native submission is confirmed, a filing or draft-cleanup failure is not an
unknown send outcome: the operation stays `sent` with `filed: false`, and the editor
remains locked for outcome inspection, never automatic redispatch. Filing changes
only the newly submitted message. Cleanup retains an original draft that changed
since preflight or whose conditional deletion cannot be confirmed.

Before publication as usable webmail, require exact-SHA CI, fresh isolated native Stalwart
and PostgreSQL fixtures, two generic users and an SMTP sink without external delivery.
Database-backed tests may not skip. Check every administrative route and asset on the
personal port, transplanted cookies, callback replay, mismatched bearer accounts and foreign
message/contact/event/blob IDs. Check desktop and constrained viewports, keyboard/focus,
MIME/Bcc and ambiguous submission. An independent security reviewer and runtime verifier
must report separately. Isolated acceptance does not authorize production authentication
changes, directory migration or a mail-domain cutover.
