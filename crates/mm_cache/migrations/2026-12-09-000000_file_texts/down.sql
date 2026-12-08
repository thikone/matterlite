ALTER TABLE files ADD COLUMN text_state TEXT NOT NULL DEFAULT 'pending';
UPDATE files SET text_state = (SELECT state FROM file_texts WHERE file_id = files.id)
WHERE id IN (SELECT file_id FROM file_texts);
DROP TABLE file_texts;
