-- Legacy sessions cannot be joined safely: SSO subjects had no issuer.
DELETE FROM sessions;
DELETE FROM sso_logins;

CREATE TABLE users (
    id BIGSERIAL PRIMARY KEY,
    issuer TEXT NOT NULL,
    subject TEXT NOT NULL CHECK (subject <> ''),
    login TEXT NOT NULL,
    display_name TEXT NOT NULL,
    role TEXT NOT NULL DEFAULT 'observer'
        CHECK (role IN ('observer', 'operator', 'mail-support', 'server-admin', 'admin')),
    disabled BOOLEAN NOT NULL DEFAULT false,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (issuer, subject),
    CHECK (issuer <> 'urn:starmin:local' OR (role = 'admin' AND NOT disabled))
);

-- One row lock serializes grant changes and the last-enabled-admin check.
CREATE TABLE user_grant_lock (id INTEGER PRIMARY KEY CHECK (id = 1));
INSERT INTO user_grant_lock VALUES (1);

ALTER TABLE sessions DROP COLUMN subject, DROP COLUMN login,
    DROP COLUMN display_name, DROP COLUMN roles;
ALTER TABLE sessions ADD COLUMN user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE;
CREATE INDEX sessions_user_id ON sessions (user_id);
