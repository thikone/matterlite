-- Attachments (MatterLite.md §8.3, §8.6): every FileInfo seen in a cached post or a file
-- search, its download and text-index states, and the local content index. The MIME type
-- and deletion time are in `json` (a deleted file is `gone`).

CREATE TABLE files (
    id TEXT PRIMARY KEY NOT NULL,
    post_id TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    name TEXT NOT NULL,
    extension TEXT NOT NULL,
    size BIGINT NOT NULL,
    create_at BIGINT NOT NULL,
    -- Relative to the account's files folder; set when downloaded.
    local_path TEXT,
    -- pending | done | evicted | skipped_size | skipped_policy | denied | gone | failed
    dl_state TEXT NOT NULL DEFAULT 'pending',
    dl_error TEXT,
    dl_attempts INTEGER NOT NULL DEFAULT 0,
    sha256 TEXT,
    last_access BIGINT,
    -- pending | indexed | unsupported | too_large | failed
    text_state TEXT NOT NULL DEFAULT 'pending',
    json TEXT NOT NULL
);
CREATE INDEX files_channel_time ON files(channel_id, create_at DESC);
CREATE INDEX files_post ON files(post_id);
CREATE INDEX files_dl_queue ON files(dl_state, create_at DESC);

-- Per chat: whether its whole file list is known (from `files/search`).
CREATE TABLE channel_file_sync (
    channel_id TEXT PRIMARY KEY NOT NULL,
    fully_listed BOOLEAN NOT NULL DEFAULT 0,
    synced_at BIGINT NOT NULL
);

-- Text of downloaded attachments; kept when the bytes are evicted.
CREATE VIRTUAL TABLE file_text_fts USING fts5(
    file_id UNINDEXED, channel_id UNINDEXED, post_id UNINDEXED, name, content,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- The files of the posts already cached.
INSERT OR IGNORE INTO files
    (id, post_id, channel_id, user_id, name, extension, size, create_at, json)
SELECT json_extract(f.value, '$.id'),
       p.id,
       p.channel_id,
       COALESCE(json_extract(f.value, '$.user_id'), p.user_id),
       COALESCE(json_extract(f.value, '$.name'), ''),
       COALESCE(json_extract(f.value, '$.extension'), ''),
       COALESCE(json_extract(f.value, '$.size'), 0),
       COALESCE(json_extract(f.value, '$.create_at'), p.create_at),
       f.value
FROM posts p, json_each(p.json, '$.metadata.files') f
WHERE COALESCE(json_extract(f.value, '$.id'), '') != ''
  AND COALESCE(json_extract(f.value, '$.delete_at'), 0) = 0;
