-- Delegated credentials store only a hash; retirement of an identity retires its tokens.
CREATE TABLE api_tokens (
    id BIGSERIAL PRIMARY KEY,
    owner_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash BYTEA NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    capabilities JSONB NOT NULL CHECK (jsonb_typeof(capabilities) = 'array' AND jsonb_array_length(capabilities) > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ,
    CHECK (expires_at > created_at)
);
CREATE INDEX api_tokens_owner ON api_tokens(owner_id);
