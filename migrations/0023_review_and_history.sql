-- Review links: a "link from this PC" people comment through without an account.
ALTER TABLE shares ADD COLUMN review INTEGER NOT NULL DEFAULT 0;
-- 0: people may view the file but are not offered the original.
ALTER TABLE shares ADD COLUMN can_download INTEGER NOT NULL DEFAULT 1;
-- Comments from before this moment are not shown to them (0: all are).
ALTER TABLE shares ADD COLUMN comments_since INTEGER NOT NULL DEFAULT 0;

-- The review link a comment came through.
ALTER TABLE file_comments ADD COLUMN share_id TEXT;
-- Private comments: who may see it besides its author, as a JSON list of
-- user:<id>, group:<id> and device:<id>. NULL: everyone who may open the file.
ALTER TABLE file_comments ADD COLUMN visible_to TEXT;
CREATE INDEX file_comments_share ON file_comments (share_id) WHERE share_id IS NOT NULL;

-- Who did it, by name, when that is no account here: a person on a paired
-- device ("anna on Laptop") or a guest of a review link.
ALTER TABLE activity_log ADD COLUMN actor TEXT;
CREATE INDEX idx_activity_order ON activity_log (timestamp DESC, id DESC);
