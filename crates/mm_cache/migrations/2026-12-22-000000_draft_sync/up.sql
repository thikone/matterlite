-- Drafts synced with the server (M9 step 10a). `dirty`: changed here and not on the server
-- yet; an empty `message` with `dirty` is a deletion to send. Drafts from before sync are
-- dirty, so the first sync uploads them rather than taking them for deleted elsewhere.
-- `extra`: the server draft's other fields (create_at, type, props, priority, files) as JSON,
-- sent back with the text so another app's attachments and settings aren't lost.
ALTER TABLE drafts ADD COLUMN dirty BOOLEAN NOT NULL DEFAULT 1;
ALTER TABLE drafts ADD COLUMN extra TEXT NOT NULL DEFAULT '';
