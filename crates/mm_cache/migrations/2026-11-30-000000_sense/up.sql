-- Sense (MatterLite-Sense.md §12): topic segments, topics and the user's corrections.
-- Everything but the corrections and label sets can be computed again.

-- One row per segment of the shown result.
CREATE TABLE sense_segments (
    channel_id TEXT NOT NULL,
    first_post TEXT NOT NULL,
    last_post TEXT NOT NULL,
    first_at BIGINT NOT NULL,
    messages INTEGER NOT NULL,
    title TEXT NOT NULL,
    title_source TEXT NOT NULL,        -- keyphrases | text | user | llm:<model>
    broad INTEGER NOT NULL,
    specific INTEGER NOT NULL,
    label TEXT,
    confidence DOUBLE NOT NULL,        -- score of its label or topic (§4.4)
    provisional BOOLEAN NOT NULL DEFAULT 0,
    PRIMARY KEY (channel_id, first_post)
);

CREATE TABLE sense_topics (
    channel_id TEXT NOT NULL,
    level TEXT NOT NULL,               -- broad | specific
    idx INTEGER NOT NULL,
    parent INTEGER,
    name TEXT NOT NULL,
    colour INTEGER NOT NULL,
    PRIMARY KEY (channel_id, level, idx)
);

-- Per chat: the level and parameter version of the stored result, the newest message
-- analysed, and the incremental counters (json).
CREATE TABLE sense_chats (
    channel_id TEXT PRIMARY KEY NOT NULL,
    level TEXT NOT NULL,
    params_version INTEGER NOT NULL,
    analysed_to TEXT,
    score_mean DOUBLE,
    score_std DOUBLE,
    time_std DOUBLE,
    llm_excluded BOOLEAN NOT NULL DEFAULT 0,
    updated_at BIGINT NOT NULL,
    json TEXT
);

-- The user's label set for a chat.
CREATE TABLE sense_labels (
    channel_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    catch_all BOOLEAN NOT NULL DEFAULT 0,
    PRIMARY KEY (channel_id, name)
);

-- The user's corrections (§5.2), keyed by post id.
CREATE TABLE sense_corrections (
    channel_id TEXT NOT NULL,
    post_id TEXT NOT NULL,
    kind TEXT NOT NULL,                -- start | join | label | title
    label TEXT,
    topic TEXT,
    title TEXT,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (channel_id, post_id, kind)
);

-- Message vectors of a model: 384 × f16 = 768 bytes per post.
CREATE TABLE sense_vectors (
    post_id TEXT NOT NULL,
    model TEXT NOT NULL,
    update_at BIGINT NOT NULL,
    vec BLOB NOT NULL,
    PRIMARY KEY (post_id, model)
);

-- Language-model answers, by hash of model + prompt inputs.
CREATE TABLE sense_llm (
    key TEXT PRIMARY KEY NOT NULL,
    model TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    tokens_in BIGINT,
    tokens_out BIGINT,
    json TEXT NOT NULL
);
