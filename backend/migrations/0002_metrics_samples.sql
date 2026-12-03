-- Panel-owned metrics samples: one row per scrape of the Stalwart Prometheus endpoint.
--
-- Counters are cumulative and reset when Stalwart restarts, so the panel records the scraped
-- values verbatim (never a fabricated zero) together with source state and the honest flags
-- needed to interpret a series: `reset_detected` (a counter decreased since the previous
-- sample) and `gap_detected` (more than two scrape intervals between samples).
CREATE TABLE metrics_samples (
    id                        BIGSERIAL   PRIMARY KEY,
    polled_at                 TIMESTAMPTZ NOT NULL,
    -- Identity of the scraped Stalwart instance, so counter resets are detected per instance.
    server_id                 TEXT        NOT NULL,
    -- SourceState as a stable label: ok | unavailable | auth_failed | disabled.
    source_state              TEXT        NOT NULL,
    -- Human-readable reason for an `unavailable` sample; null otherwise.
    source_reason             TEXT,
    -- Raw Prometheus series, name -> value; absent names are not invented.
    counters                  JSONB       NOT NULL DEFAULT '{}'::jsonb,
    gauges                    JSONB       NOT NULL DEFAULT '{}'::jsonb,
    expected_interval_seconds INTEGER     NOT NULL,
    reset_detected            BOOLEAN     NOT NULL DEFAULT FALSE,
    gap_detected              BOOLEAN     NOT NULL DEFAULT FALSE
);
CREATE INDEX metrics_samples_polled_at ON metrics_samples (polled_at DESC);
CREATE INDEX metrics_samples_server ON metrics_samples (server_id, polled_at DESC);
