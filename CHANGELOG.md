# Changelog

## 0.1.26

### Added

- Mailbox administration, mailing lists, delivery rules and delivery queue actions
  through the mail server API.
- Audited mailbox reads, scoped API credentials and administrator controls.
- Native directory administration: create, edit and delete groups and calendar
  resources, add or remove one mailbox from a group, edit group and resource
  aliases, and manage resource delegates. Membership and delegate changes
  require permission to read mail as well as directory management; every write
  is audited and read back. Native roles and OAuth client registrations are
  visible without secrets.
- Domain and DKIM administration: create, edit and delete domains, inspect the
  automatic DKIM policy, change the RSA key size with an exact precondition and
  read the published DNS zone. The response reports whether the server-side
  activation was confirmed.
- Background tasks and reports: read native tasks and index queues, reschedule
  a selected `StoreMaintenance` task or outgoing DMARC/TLS report, and delete one
  selected incoming DMARC/TLS report after an exact-summary confirmation and an
  absence readback. ARF reports show receipt and expiry metadata only.
- Server settings and observability: edit SMTP, JMAP, IMAP, HTTP, retention and
  connection limits with readback and activation, run confirmed maintenance
  actions and fixed synthetic diagnostics, inspect event logs, cluster-node
  leases and blocked IPs, and control native telemetry and tracing. TLS and ACME
  metadata is read-only.
- Personal webmail with folders, search, attachments and message cleanup.
- The administrative panel can be mounted under a path prefix while personal
  webmail serves the root; both use the same native OAuth client and keep
  separate listeners, API surfaces and sessions.

### Changed

- Native writes use exact preconditions and a fresh readback. An unknown
  outcome is reported as such and requires a new read before another attempt.
- Retention settings now use `archiveDeletedEmailsFor` from Stalwart v1.2.3;
  API clients must replace `archiveDeletedItemsFor` with the new field.

### Fixed

- Long IP-block and server-log tables use the available height and keep pagination in view.
- Dashboard details show recent matching log events for mail intake and authentication failures.
  An unavailable source is shown separately from an empty result.

### Status

Early development. Personal webmail is integrated with the native server;
full desktop-mail-client parity is not claimed. See [the webmail contract](docs/webmail.md).

## 0.1.25

### Added

- Mailbox administration, mailing lists, delivery rules and delivery queue actions
  through the mail server API.
- Audited mailbox reads, scoped API credentials and administrator controls.
- Native directory administration: create, edit and delete groups and calendar
  resources, add or remove one mailbox from a group, edit group and resource
  aliases, and manage resource delegates. Membership and delegate changes
  require permission to read mail as well as directory management; every write
  is audited and read back. Native roles and OAuth client registrations are
  visible without secrets.
- Domain and DKIM administration: create, edit and delete domains, inspect the
  automatic DKIM policy, change the RSA key size with an exact precondition and
  read the published DNS zone. The response reports whether the server-side
  activation was confirmed.
- Background tasks and reports: read native tasks and index queues, reschedule
  a selected `StoreMaintenance` task or outgoing DMARC/TLS report, and delete one
  selected incoming DMARC/TLS report after an exact-summary confirmation and an
  absence readback. ARF reports show receipt and expiry metadata only.
- Server settings and observability: edit SMTP, JMAP, IMAP, HTTP, retention and
  connection limits with readback and activation, run confirmed maintenance
  actions and fixed synthetic diagnostics, inspect event logs, cluster-node
  leases and blocked IPs, and control native telemetry and tracing. TLS and ACME
  metadata is read-only.
- Personal webmail with folders, search, attachments and message cleanup.
- The administrative panel can be mounted under a path prefix while personal
  webmail serves the root; both use the same native OAuth client and keep
  separate listeners, API surfaces and sessions.

### Changed

- Native writes use exact preconditions and a fresh readback. An unknown
  outcome is reported as such and requires a new read before another attempt.
- Retention settings now use `archiveDeletedEmailsFor` from Stalwart v1.2.3;
  API clients must replace `archiveDeletedItemsFor` with the new field.

### Fixed

- Long IP-block and server-log tables use the available height and keep pagination in view.
- Dashboard details show recent matching log events for mail intake and authentication failures.
  An unavailable source is shown separately from an empty result.

### Status

Early development. Personal webmail is integrated with the native server;
full desktop-mail-client parity is not claimed. See [the webmail contract](docs/webmail.md).

## 0.1.24

### Added

- Mailbox administration, mailing lists, delivery rules and delivery queue actions
  through the mail server API.
- Audited mailbox reads, scoped API credentials and administrator controls.
- Native directory administration: create, edit and delete groups and calendar
  resources, add or remove one mailbox from a group, and read native roles and
  OAuth client registrations without exposing secrets. Changing membership
  requires permission to read mail as well as directory management.
- Domain and DKIM administration: create, edit and delete domains, inspect the
  automatic DKIM policy, change the RSA key size with an exact precondition and
  read the published DNS zone. The response reports whether the server-side
  activation was confirmed.
- Background tasks and reports: read native tasks and index queues, reschedule
  a selected `StoreMaintenance` task or outgoing DMARC/TLS report, and delete one
  selected incoming DMARC/TLS report after an exact-summary confirmation and an
  absence readback. ARF reports show receipt and expiry metadata only.
- Server settings and observability: edit SMTP, JMAP, IMAP, HTTP, retention and
  connection limits with readback and activation, run confirmed maintenance
  actions and fixed synthetic diagnostics, inspect event logs, cluster-node
  leases and blocked IPs, and control native telemetry and tracing. TLS and ACME
  metadata is read-only.
- Personal webmail with folders, search, attachments and message cleanup.
- The administrative panel can be mounted under a path prefix while personal
  webmail serves the root; both use the same native OAuth client and keep
  separate listeners, API surfaces and sessions.

### Changed

- Native writes use exact preconditions and a fresh readback. An unknown
  outcome is reported as such and requires a new read before another attempt.
- Retention settings now use `archiveDeletedEmailsFor` from Stalwart v1.2.3;
  API clients must replace `archiveDeletedItemsFor` with the new field.

### Fixed

- Long IP-block and server-log tables use the available height and keep pagination in view.
- Dashboard details show recent matching log events for mail intake and authentication failures.
  An unavailable source is shown separately from an empty result.

### Status

Early development. Personal webmail is integrated with the native server;
full desktop-mail-client parity is not claimed. See [the webmail contract](docs/webmail.md).

## 0.1.23

### Added

- Mailbox administration, mailing lists, delivery rules and delivery queue actions
  through the mail server API.
- Audited mailbox reads, scoped API credentials and administrator controls.
- Personal webmail with folders, search, attachments and message cleanup.

### Fixed

- Retention settings now use `archiveDeletedEmailsFor` from Stalwart v1.2.3;
  API clients must replace `archiveDeletedItemsFor` with the new field.
- Long IP-block and server-log tables use the available height and keep pagination in view.
- Dashboard details show recent matching log events for mail intake and authentication failures.
  An unavailable source is shown separately from an empty result.

### Status

Early development. Personal webmail remains under native integration validation;
full desktop-mail-client parity is not claimed. See [the webmail contract](docs/webmail.md).

## 0.1.22

### Added

- Mailbox administration, mailing lists, delivery rules and delivery queue actions
  through the mail server API.
- Audited mailbox reads, scoped API credentials and administrator controls.
- Personal webmail with folders, search, attachments and message cleanup.

### Fixed

- Long IP-block and server-log tables use the available height and keep pagination in view.
- Dashboard details show recent matching log events for mail intake and authentication failures.
  An unavailable source is shown separately from an empty result.

### Status

Early development. Personal webmail remains under native integration validation;
full desktop-mail-client parity is not claimed. See [the webmail contract](docs/webmail.md).
