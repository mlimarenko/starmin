-- The personal webmail detects the browser language by default: `auto` joins the two explicit
-- choices. Existing rows keep their exact meaning and no data migration is needed — `auto` is
-- only a new accepted value, and a client that stores nothing still resolves to it.
ALTER TABLE mail_preferences DROP CONSTRAINT mail_preferences_locale_check;
ALTER TABLE mail_preferences
    ADD CONSTRAINT mail_preferences_locale_check CHECK (locale IN ('auto', 'en', 'ru'));
