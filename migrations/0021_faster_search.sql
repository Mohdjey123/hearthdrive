-- Finding files by name, and opening big folders, without reading everything.

-- By name, folders first: the order search results are in. Written `+ 0` so
-- only a search asks for it. Any query with `is_dir = 0` would match a plain
-- column, and nearly every file is one.
CREATE INDEX idx_files_name ON files (is_dir + 0 DESC, filename COLLATE NOCASE);
DROP INDEX idx_files_filename;

-- A folder's contents in the order they are shown, and what else they can be
-- sorted by (a folder of thousands is sorted without reading its files).
CREATE INDEX idx_files_folder ON files (root_id, parent_path, is_dir DESC, filename COLLATE NOCASE, modified_at, size);
DROP INDEX idx_files_parent;

-- Every three letters in a row of each name, by the row of the file. The rows
-- of `files` keep their numbers as long as the database is never VACUUMed.
CREATE VIRTUAL TABLE file_names USING fts5(
    filename, content = '', contentless_delete = 1, detail = none, tokenize = 'trigram'
);

-- Files that were here before are added in the background (half a minute for
-- a million): done up to row `at`, of those up to row `until`.
CREATE TABLE file_names_fill (at INTEGER NOT NULL, until INTEGER NOT NULL);
INSERT INTO file_names_fill SELECT 0, COALESCE(MAX(rowid), 0) FROM files;

CREATE TRIGGER files_name_added AFTER INSERT ON files BEGIN
    INSERT INTO file_names (rowid, filename) VALUES (NEW.rowid, NEW.filename);
END;
CREATE TRIGGER files_name_gone AFTER DELETE ON files BEGIN
    DELETE FROM file_names WHERE rowid = OLD.rowid;
END;
CREATE TRIGGER files_name_changed AFTER UPDATE OF filename ON files WHEN OLD.filename IS NOT NEW.filename BEGIN
    DELETE FROM file_names WHERE rowid = OLD.rowid;
    INSERT INTO file_names (rowid, filename) VALUES (NEW.rowid, NEW.filename);
END;
