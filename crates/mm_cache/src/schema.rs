// SPDX-License-Identifier: AGPL-3.0-only

//! Diesel table definitions for `migrations/` (written by hand; `posts_fts` is used through
//! `sql_query`).

diesel::table! {
    kv (key) {
        key -> Text,
        value -> Text,
    }
}

diesel::table! {
    users (id) {
        id -> Text,
        update_at -> BigInt,
        json -> Text,
    }
}

diesel::table! {
    teams (id) {
        id -> Text,
        json -> Text,
    }
}

diesel::table! {
    team_members (team_id) {
        team_id -> Text,
        json -> Text,
    }
}

diesel::table! {
    channels (id) {
        id -> Text,
        team_id -> Text,
        json -> Text,
    }
}

diesel::table! {
    channel_members (channel_id) {
        channel_id -> Text,
        json -> Text,
    }
}

diesel::table! {
    posts (id) {
        id -> Text,
        channel_id -> Text,
        root_id -> Text,
        user_id -> Text,
        create_at -> BigInt,
        update_at -> BigInt,
        json -> Text,
    }
}

diesel::table! {
    timeline_ranges (owner_kind, owner_id, oldest_at, oldest_id) {
        owner_kind -> Text,
        owner_id -> Text,
        oldest_at -> BigInt,
        oldest_id -> Text,
        newest_at -> BigInt,
        newest_id -> Text,
        recent -> Bool,
        start -> Bool,
    }
}

diesel::table! {
    timeline_empty (owner_kind, owner_id) {
        owner_kind -> Text,
        owner_id -> Text,
    }
}

diesel::table! {
    preferences (category, name) {
        category -> Text,
        name -> Text,
        value -> Text,
    }
}

diesel::table! {
    categories (team_id) {
        team_id -> Text,
        json -> Text,
    }
}

diesel::table! {
    roles (name) {
        name -> Text,
        json -> Text,
    }
}

diesel::table! {
    emoji (name) {
        name -> Text,
        json -> Text,
    }
}

diesel::table! {
    threads (id) {
        id -> Text,
        json -> Text,
    }
}

diesel::table! {
    channel_sync (channel_id) {
        channel_id -> Text,
        newest_synced_at -> BigInt,
        backfilled_to -> Nullable<BigInt>,
        last_full_check -> BigInt,
        priority -> Integer,
    }
}

diesel::table! {
    outbox (pending_post_id) {
        pending_post_id -> Text,
        channel_id -> Text,
        root_id -> Text,
        message -> Text,
        props_json -> Text,
        file_ids -> Text,
        first_attempt_at -> BigInt,
        last_attempt_at -> BigInt,
        state -> Text,
    }
}

diesel::table! {
    drafts (channel_id, root_id) {
        channel_id -> Text,
        root_id -> Text,
        message -> Text,
        updated_at -> BigInt,
        dirty -> Bool,
        extra -> Text,
    }
}

diesel::table! {
    former_chats (channel_id) {
        channel_id -> Text,
        left_at -> BigInt,
    }
}

diesel::table! {
    sense_segments (channel_id, first_post) {
        channel_id -> Text,
        first_post -> Text,
        last_post -> Text,
        first_at -> BigInt,
        messages -> Integer,
        title -> Text,
        title_source -> Text,
        broad -> Integer,
        specific -> Integer,
        label -> Nullable<Text>,
        confidence -> Double,
        provisional -> Bool,
    }
}

diesel::table! {
    sense_topics (channel_id, level, idx) {
        channel_id -> Text,
        level -> Text,
        idx -> Integer,
        parent -> Nullable<Integer>,
        name -> Text,
        colour -> Integer,
    }
}

diesel::table! {
    sense_chats (channel_id) {
        channel_id -> Text,
        level -> Text,
        params_version -> Integer,
        analysed_to -> Nullable<Text>,
        score_mean -> Nullable<Double>,
        score_std -> Nullable<Double>,
        time_std -> Nullable<Double>,
        llm_excluded -> Bool,
        updated_at -> BigInt,
        json -> Nullable<Text>,
    }
}

diesel::table! {
    sense_labels (channel_id, name) {
        channel_id -> Text,
        position -> Integer,
        name -> Text,
        description -> Text,
        catch_all -> Bool,
    }
}

diesel::table! {
    sense_vectors (post_id, model) {
        post_id -> Text,
        model -> Text,
        update_at -> BigInt,
        vec -> Binary,
    }
}

diesel::table! {
    sense_llm (key) {
        key -> Text,
        model -> Text,
        created_at -> BigInt,
        tokens_in -> Nullable<BigInt>,
        tokens_out -> Nullable<BigInt>,
        json -> Text,
    }
}

diesel::table! {
    sense_corrections (channel_id, post_id, kind) {
        channel_id -> Text,
        post_id -> Text,
        kind -> Text,
        label -> Nullable<Text>,
        topic -> Nullable<Text>,
        title -> Nullable<Text>,
        created_at -> BigInt,
    }
}

diesel::table! {
    files (id) {
        id -> Text,
        post_id -> Text,
        channel_id -> Text,
        user_id -> Text,
        name -> Text,
        extension -> Text,
        size -> BigInt,
        create_at -> BigInt,
        local_path -> Nullable<Text>,
        dl_state -> Text,
        dl_error -> Nullable<Text>,
        dl_attempts -> Integer,
        sha256 -> Nullable<Text>,
        last_access -> Nullable<BigInt>,
        json -> Text,
    }
}

diesel::table! {
    file_texts (file_id) {
        file_id -> Text,
        state -> Text,
        extractor -> Text,
        version -> Integer,
        text_len -> BigInt,
        truncated -> Bool,
        error -> Nullable<Text>,
        extracted_at -> BigInt,
    }
}

diesel::table! {
    channel_file_sync (channel_id) {
        channel_id -> Text,
        fully_listed -> Bool,
        synced_at -> BigInt,
    }
}
