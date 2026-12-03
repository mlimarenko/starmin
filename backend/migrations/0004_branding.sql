-- Panel branding: the single row (id = 1) an administrator customises. Starmin's own
-- look lives here rather than in the deployment configuration, so a change is audited,
-- survives a restart and can be reset in one request. Colours are stored as `#rrggbb`,
-- the favicon as the uploaded raster's own bytes.
CREATE TABLE branding (
    id                SMALLINT    PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    product_name      TEXT        NOT NULL,
    logo_text         TEXT        NOT NULL,
    light_primary     TEXT        NOT NULL,
    light_accent      TEXT        NOT NULL,
    dark_primary      TEXT        NOT NULL,
    dark_accent       TEXT        NOT NULL,
    favicon           BYTEA,
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_by        TEXT        NOT NULL
);

-- The product name is always shown; every colour is a strict `#rrggbb` literal. The
-- server writes only values matching these rules, and the constraints keep a manual
-- database edit from turning into an unstyled panel.
ALTER TABLE branding
    ADD CONSTRAINT branding_product_name_length CHECK (char_length(product_name) BETWEEN 1 AND 40),
    ADD CONSTRAINT branding_logo_text_length CHECK (char_length(logo_text) BETWEEN 1 AND 40),
    ADD CONSTRAINT branding_light_primary_hex CHECK (light_primary ~ '^#[0-9a-f]{6}$'),
    ADD CONSTRAINT branding_light_accent_hex CHECK (light_accent ~ '^#[0-9a-f]{6}$'),
    ADD CONSTRAINT branding_dark_primary_hex CHECK (dark_primary ~ '^#[0-9a-f]{6}$'),
    ADD CONSTRAINT branding_dark_accent_hex CHECK (dark_accent ~ '^#[0-9a-f]{6}$'),
    ADD CONSTRAINT branding_favicon_size CHECK (octet_length(favicon) <= 65536);

INSERT INTO branding (
    id, product_name, logo_text,
    light_primary, light_accent, dark_primary, dark_accent, updated_by
) VALUES (
    1, 'Starmin', 'Starmin',
    '#4f46e5', '#0d9488', '#818cf8', '#2dd4bf', 'starmin'
);
