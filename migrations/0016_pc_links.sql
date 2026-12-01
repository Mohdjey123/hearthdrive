-- "Link from this PC": a share link that points at this computer, which
-- serves the file itself to the link page (iroh in the browser). Nothing is
-- uploaded anywhere. `provider` is `pc` for these.
ALTER TABLE shares ADD COLUMN token_hash TEXT;     -- BLAKE3 of the link's secret token (hex)
ALTER TABLE shares ADD COLUMN password_hash TEXT;  -- Argon2id, when the link has a password
ALTER TABLE shares ADD COLUMN local_path TEXT;     -- a shared folder's zip, kept while the link lasts
