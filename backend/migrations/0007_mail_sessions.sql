-- Mail-user credentials never share operator identities or sessions.
CREATE TABLE mail_sessions (
    token_hash BYTEA PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    csrf_token TEXT NOT NULL,
    issuer TEXT NOT NULL,
    subject TEXT NOT NULL,
    display_name TEXT NOT NULL,
    account_binding JSONB NOT NULL,
    token_ciphertext BYTEA NOT NULL,
    key_id TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    absolute_expires_at TIMESTAMPTZ NOT NULL,
    idle_expires_at TIMESTAMPTZ NOT NULL,
    CHECK (absolute_expires_at > created_at),
    CHECK (idle_expires_at <= absolute_expires_at)
);
CREATE INDEX mail_sessions_expiry ON mail_sessions (absolute_expires_at);
CREATE TABLE mail_sso_logins (
    state_hash BYTEA PRIMARY KEY CHECK (octet_length(state_hash) = 32),
    binding_hash BYTEA NOT NULL CHECK (octet_length(binding_hash) = 32),
    pending_ciphertext BYTEA NOT NULL,
    key_id TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL DEFAULT now() + interval '10 minutes'
);
CREATE INDEX mail_sso_logins_expiry ON mail_sso_logins (expires_at);
