-- Browser binding for pending SSO sign-ins.
--
-- Without it a callback carries only `state`, which an attacker who is allowed to sign in can
-- obtain for their own flow. Browsing a victim to our callback then trades the attacker's code
-- (the attacker knows that flow's PKCE verifier) and opens the victim's session as the attacker.
--
-- The browser that starts a sign-in gets an opaque cookie; only its SHA-256 is kept here. The
-- callback must present the matching cookie before the row is consumed and any code is traded.
-- Existing sign-ins cannot prove a browser binding and must start again after this upgrade.
-- Invalidate those short-lived flows rather than retaining nullable, unusable state.
DELETE FROM sso_logins;
ALTER TABLE sso_logins ADD COLUMN binding_hash BYTEA NOT NULL;
