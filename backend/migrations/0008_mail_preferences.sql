-- Local presentation preferences of a mail user. Stalwart remains the only source of truth for
-- identities, signatures and Sieve rules; only presentation choices the native server does not
-- own are stored here, keyed by the same OIDC (issuer, subject) that owns the session.
CREATE TABLE mail_preferences (
    issuer TEXT NOT NULL,
    subject TEXT NOT NULL,
    locale TEXT NOT NULL CHECK (locale IN ('en', 'ru')),
    theme TEXT NOT NULL CHECK (theme IN ('system', 'light', 'dark')),
    density TEXT NOT NULL CHECK (density IN ('comfortable', 'compact')),
    messages_per_page SMALLINT NOT NULL CHECK (messages_per_page BETWEEN 10 AND 100),
    default_folder TEXT CHECK (default_folder IS NULL OR length(default_folder) BETWEEN 1 AND 255),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (issuer, subject)
);
