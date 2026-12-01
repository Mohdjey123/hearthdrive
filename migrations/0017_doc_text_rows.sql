-- Which row of doc_text holds each file's text. doc_text is a full-text
-- table whose file_id is not indexed, so finding a file's text by file_id
-- read the whole table: seconds per document once there were many, all of it
-- holding the write lock while the document reader replaced text.

CREATE TABLE doc_text_rows (
    file_id TEXT PRIMARY KEY,
    row     INTEGER NOT NULL
) WITHOUT ROWID;

-- Keep one copy of each file's text (the newest), and none for files no
-- longer read.
DELETE FROM doc_text
WHERE rowid NOT IN (SELECT MAX(rowid) FROM doc_text GROUP BY file_id)
   OR file_id NOT IN (SELECT file_id FROM doc_state);

INSERT INTO doc_text_rows (file_id, row) SELECT file_id, rowid FROM doc_text;

DROP TRIGGER doc_state_gone;
CREATE TRIGGER doc_state_gone AFTER DELETE ON doc_state BEGIN
    DELETE FROM doc_text WHERE rowid = (SELECT row FROM doc_text_rows WHERE file_id = OLD.file_id);
    DELETE FROM doc_text_rows WHERE file_id = OLD.file_id;
END;
