# Native spam configuration tests

`spam/rules_native.rs` is included by the owning spam routes module. Its opt-in test
creates uniquely named rules for all seven native variants, patches metadata through
the same function as the REST handler, confirms fresh readback, checks immutable name
rejection and preserves type/condition. Each owned rule is destroyed after the check.
The second test covers typed collection lifecycles, expression compiler rejection and singleton
settings/model round trips. It restores singleton state after each check. Neither test fetches the
global rule catalogue or sends mail.

The pinned official native image is identified by the digest in
`deploy/stalwart/source.json`. Use only a **new, dedicated disposable** container, never
an existing installation. The tests check the pinned image, the binary version and the
container's loopback port mapping. Keep its storage/configuration snapshot outside
the repository; remove the dedicated container after testing. On failure, inspect
and remove any remaining `STARMIN`-prefixed test rules before destroying the container.

Fixture configuration for its private `/etc/stalwart/config.json`:

```json
{"@type":"RocksDb","path":"/var/lib/stalwart/data","cacheSize":16777216,"bufferSize":16777216}
```

Pass `STALWART_RECOVERY_MODE=1`, `STALWART_HOSTNAME=mail.example.com` and
`STALWART_RECOVERY_ADMIN` via a private environment file. Generate a random password;
never echo its value. Publish only `127.0.0.1:<unused-port>:8080`, and use one bounded
`harness wait-for --cmd 'curl -fsS -o /dev/null http://127.0.0.1:<port>/.well-known/jmap' --timeout 30`.

Set `STARMIN_NATIVE_CONTAINER` (a unique `starmin-spam-editors-native-` name),
`STARMIN_NATIVE_URL`, `STARMIN_NATIVE_PASSWORD_FILE`
and `STARMIN_NATIVE_DISPOSABLE=1` for that container. Then, from `backend/`:

```sh
cargo test native_rule_metadata_patch_preserves_all_variants -- --ignored --nocapture
cargo test native_typed_spam_collections_and_singletons_round_trip -- --ignored --nocapture
```

Use the repository's admitted Cargo wrapper and a worktree-specific target directory.
Database-backed route tests run separately with `STARMIN_TEST_REQUIRE_DB=1` and a
private `DATABASE_URL`; they verify roles, CSRF, scoped tokens and audited failures.
