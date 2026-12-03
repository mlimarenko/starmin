-- Reserve a send operation before any native dispatch. Pending is deliberately not retryable:
-- a timeout or lost response cannot establish that SMTP submission did not happen.
-- Rejected is terminal for the operation key, but releases the draft only when the
-- handler proves no message was queued, including a conclusive native prequeue rejection.
CREATE TABLE mail_operations (
    issuer TEXT NOT NULL,
    subject TEXT NOT NULL,
    account_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    source_draft_id TEXT,
    status TEXT NOT NULL CHECK (status IN ('pending', 'sent', 'rejected')),
    email_id TEXT,
    submission_id TEXT,
    filed BOOLEAN NOT NULL DEFAULT false,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (issuer, subject, account_id, operation_id),
    UNIQUE (issuer, subject, account_id, source_draft_id),
    CHECK ((status = 'rejected') = (source_draft_id IS NULL))
);

-- Only references and metadata, never attachment bytes or a bearer token.
CREATE TABLE mail_uploads (
    issuer TEXT NOT NULL,
    subject TEXT NOT NULL,
    account_id TEXT NOT NULL,
    blob_id TEXT NOT NULL,
    mime TEXT NOT NULL,
    size BIGINT NOT NULL CHECK (size >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (issuer, subject, account_id, blob_id)
);
