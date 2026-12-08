-- API keys minted for a user (e.g. by the mobile OIDC sign-in) act as that
-- user and disappear with them. Admin-created keys keep a NULL owner.
ALTER TABLE api_keys ADD COLUMN user_id TEXT REFERENCES users(id) ON DELETE CASCADE;
