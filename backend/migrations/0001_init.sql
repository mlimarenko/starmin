-- Operator sessions. The cookie holds a random token; the database keeps only its SHA-256.
CREATE TABLE sessions (
    token_hash   BYTEA PRIMARY KEY,
    subject      TEXT        NOT NULL,          -- local:<login> | sso:<sub>
    login        TEXT        NOT NULL,
    display_name TEXT        NOT NULL,
    roles        TEXT[]      NOT NULL,
    csrf_token   TEXT        NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX sessions_expires_at ON sessions (expires_at);

-- Pending SSO sign-ins: state → PKCE verifier and where to return.
CREATE TABLE sso_logins (
    state         TEXT PRIMARY KEY,
    pkce_verifier TEXT        NOT NULL,
    return_to     TEXT        NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Operator audit log: who did what to which object, with what outcome.
CREATE TABLE audit_log (
    id         BIGSERIAL PRIMARY KEY,
    at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    actor      TEXT        NOT NULL,
    actor_name TEXT        NOT NULL,
    action     TEXT        NOT NULL,
    target     TEXT        NOT NULL,
    details    JSONB       NOT NULL DEFAULT '{}'::jsonb,
    outcome    TEXT        NOT NULL CHECK (outcome IN ('ok', 'error')),
    error      TEXT,
    client_ip  TEXT
);
CREATE INDEX audit_log_at ON audit_log (at DESC);
CREATE INDEX audit_log_target ON audit_log (target);
CREATE INDEX audit_log_actor ON audit_log (actor);
