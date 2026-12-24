-- Small copies of big videos, and comments at a moment of a video.

-- Folders whose videos get a small copy, in "Optimized" inside the folder.
CREATE TABLE optimize_folders (
    folder_id  TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    root_id    TEXT NOT NULL REFERENCES storage_roots(id) ON DELETE CASCADE,
    height     INTEGER NOT NULL,           -- 540 | 720 | 1080
    created_by TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

-- What was done for each video. Made again when the video changes.
CREATE TABLE optimized (
    file_id     TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    root_id     TEXT NOT NULL REFERENCES storage_roots(id) ON DELETE CASCADE,
    modified_at INTEGER,                   -- the video's mtime when it was read
    status      TEXT NOT NULL,             -- done | small | failed
    copy_id     TEXT,                      -- the copy, a file like any other
    height      INTEGER,
    error       TEXT,
    made_at     INTEGER NOT NULL
);
CREATE INDEX idx_optimized_copy ON optimized (copy_id) WHERE copy_id IS NOT NULL;

ALTER TABLE file_comments ADD COLUMN at_ms INTEGER;
