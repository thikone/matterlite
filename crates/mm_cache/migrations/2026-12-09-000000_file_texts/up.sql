-- Text extraction (M6 step 7) gets its own table: `files` was at diesel's 16 columns, so
-- there was no room for the extractor, its version or an error; and the text outlives the
-- bytes (eviction) and is written by the extractor, not by downloads. A file without a row
-- isn't extracted yet.

CREATE TABLE file_texts (
    file_id TEXT PRIMARY KEY NOT NULL,
    -- indexed | unsupported | too_large | failed
    state TEXT NOT NULL,
    -- `text`, `pdf`, `docx`, … ('' when there was none) and `ml_extract::VERSION`: files
    -- extracted by an older version are extracted again while their bytes are on disk.
    extractor TEXT NOT NULL DEFAULT '',
    version INTEGER NOT NULL DEFAULT 0,
    -- UTF-8 bytes of text in `file_text_fts`, and whether it was cut at the limit.
    text_len BIGINT NOT NULL DEFAULT 0,
    truncated BOOLEAN NOT NULL DEFAULT 0,
    error TEXT,
    extracted_at BIGINT NOT NULL
);

INSERT INTO file_texts (file_id, state, extracted_at)
SELECT id, text_state, 0 FROM files WHERE text_state != 'pending';

ALTER TABLE files DROP COLUMN text_state;
