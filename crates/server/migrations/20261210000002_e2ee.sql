-- E2EE support: users can publish an X25519 public key (base64, 44 chars)
-- for clients to seal channel messages to them; message content becomes
-- opaque envelope maps, which are larger than plain text, so widen the
-- column from VARCHAR(4000) to TEXT.

ALTER TABLE users ADD COLUMN public_key VARCHAR(100) NULL;

ALTER TABLE messages MODIFY content TEXT NOT NULL;