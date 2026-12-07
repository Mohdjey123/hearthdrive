-- Documents are found by their kind (pdf, docx and so on) or their tags. This
-- index finds them by kind without reading every file.

CREATE INDEX IF NOT EXISTS idx_files_doc_ext ON files (lower(extension)) WHERE is_dir = 0;
