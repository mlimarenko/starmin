# Changelog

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
