# Provenance of Warp-derived code

Reference: `C:\Projects\Libs\warp-terminal` @ `5bb7bcc6a` (2026-11-06)

One row per imported unit: a whole crate (Tier A) or a file/module (Tier B and C).
Status: `verbatim` (unchanged since import), `adapted` (modified), `rewritten` (only the ideas
remain), `snippet` (a few functions copied into new code). See AGENTS.md for the procedure.

| MatterLite path | Warp source | Commit | Status | License | Notes |
|---|---|---|---|---|---|
| crates/warp_errors/ | crates/warp_errors/ | 5bb7bcc6a | adapted | AGPL-3.0 | removed Sentry reporting and websocket classification; errors are logged only |
| crates/string-offset/ | crates/string-offset/ | 5bb7bcc6a | verbatim | AGPL-3.0 | |
| crates/sum_tree/ | crates/sum_tree/ | 5bb7bcc6a | verbatim | AGPL-3.0 | |
| crates/markdown_parser/ | crates/markdown_parser/ | 5bb7bcc6a | verbatim | AGPL-3.0 | |
| crates/settings_value/ | crates/settings_value/ | 5bb7bcc6a | adapted | AGPL-3.0 | derive tests enable the `derive` feature through a dev-dependency |
| crates/settings_value_derive/ | crates/settings_value_derive/ | 5bb7bcc6a | verbatim | AGPL-3.0 | |
| crates/command/ | crates/command/ | 5bb7bcc6a | verbatim | AGPL-3.0 | |
| crates/warp_util/ | crates/warp_util/ | 5bb7bcc6a | adapted | AGPL-3.0 | Tier C: kept content_version, file, file_type, path, standardized_path, user_input, windows; removed git, worktree, remote-host, sync and on_cancel helpers |
| crates/warpui_core/ | crates/warpui_core/ | 5bb7bcc6a | adapted | MIT | removed the TUI front-end (`tui` feature, elements/tui, runtime), wasm deps, telemetry and app focus telemetry, traces, the defer_scene_build and log_named_telemetry_events features; Roboto path points at assets/; test GIF moved to test_data/; `notification_clicked` also runs on Windows and Linux (M7 step 2); `UnreadBadge` and `set_unread_badge` (M7 step 3a); `EventHandler::on_scroll_wheel` is told whether the delta is precise (M9 step 1b); `AssetCache::bundled_bytes` (M9 step 6) |
| crates/warpui/ | crates/warpui/ | 5bb7bcc6a | adapted | MIT | removed the wasm platform, wasm deps and all wasm-only code paths (browser soft keyboard, is_mobile_device); only the list and scrolling examples; font tests read assets/bundled/fonts; Windows clipboard tests serialised; notification clicks reach `on_notification_clicked` with the data on Windows (toast activation) and Linux (the default action), toasts honour `play_sound` (M7 step 2); the taskbar overlay (`winit/windows/taskbar_badge.rs`, new) and the dock badge label (M7 step 3a); an unhandled key press with Ctrl and without Alt is not sent on as typed text, as with Cmd (M9 step 5) |
| crates/virtual_fs/ | crates/virtual_fs/ | 5bb7bcc6a | adapted | AGPL-3.0 | test helper for warpui; one clippy fix |
| crates/asset_cache/ | crates/asset_cache/ | 5bb7bcc6a | adapted | AGPL-3.0 | wasm branches removed |
| crates/asset_macro/ | crates/asset_macro/ | 5bb7bcc6a | adapted | AGPL-3.0 | assets resolved from the repository assets/ dir; remote_asset! removed; bundled_or_fetched_asset! always bundles; warp_util::assets constants inlined |
| crates/warpui_extras/ | crates/warpui_extras/ | 5bb7bcc6a | adapted | AGPL-3.0 | removed registry, UserDefaults and localStorage preference stores; TOML and JSON-file stores always built; wasm branch removed; preference errors show their cause |
| crates/warp_features/ | crates/warp_features/ | 5bb7bcc6a | adapted | AGPL-3.0 | flags cut to the four MatterLite code checks; no release-channel flag lists, changelog descriptions, per-user flag preferences or integration_tests feature |
| crates/settings/ | crates/settings/ | 5bb7bcc6a | adapted | AGPL-3.0 | no integration_tests feature (new_with_defaults is test-only); no cloud sync (`SyncToCloud`, sync-only callbacks and manager queries); no GUI/TUI surfaces (`SettingsMode`, `SettingSurfaces`, the `surface` attribute) |
| crates/warp_core/ | crates/warp_core/ | 5bb7bcc6a | adapted | AGPL-3.0 | Tier B: kept app_id, assertions, async, features, platform, safe_log, ui (appearance, theme, icons, color, builder), user_preferences; removed channels, context flags, telemetry, execution mode, sync queue, semantic selection and the other Warp product modules; safe_log full output in debug builds; Icon enum cut to the icons MatterLite uses; no external product (integration logo) icons; `WarpTheme` carries MatterLite's optional chat palette (`ui/theme/chat.rs` is new code); setters, `Fill::stops`/`with_stop` and chat colours by name for the theme tools, and the Trash, Pencil and Upload icons (M9 step 6) |
| crates/warp_core/src/paths.rs | crates/warp_core/src/paths.rs | 5bb7bcc6a | rewritten | AGPL-3.0 | MatterLite storage layout (§9); portable data/ detection kept |
| crates/ui_components/ | crates/ui_components/ | 5bb7bcc6a | adapted | AGPL-3.0 | library example embeds the repository assets/ |
| crates/vim/ | crates/vim/ | 5bb7bcc6a | adapted | AGPL-3.0 | the per-event log line is a trace without the event (it carries typed text); no warp_core dependency |
| crates/ipynb_parser/ | crates/ipynb_parser/ | 5bb7bcc6a | verbatim | AGPL-3.0 | needed by warp_editor (notebook rendering) |
| crates/warp_editor/ | crates/editor/ | 5bb7bcc6a | adapted | AGPL-3.0 | debug check uses cfg!(debug_assertions) instead of Warp channels; clippy 1.98 fixes |
| crates/languages/ | crates/languages/ | 5bb7bcc6a | adapted | AGPL-3.0 | warp_editor dependency through the workspace |
| crates/syntax_tree/ | crates/syntax_tree/ | 5bb7bcc6a | verbatim | AGPL-3.0 | |
| crates/watcher/ | crates/watcher/ | 5bb7bcc6a | verbatim | AGPL-3.0 | |
| crates/warp_files/ | crates/warp_files/ | 5bb7bcc6a | adapted | AGPL-3.0 | local files only: removed the remote-host backend (remote_server) and git repository subscriptions (repo_metadata); paths canonicalized with dunce |
| crates/fuzzy_match/ | crates/fuzzy_match/ | 5bb7bcc6a | verbatim | AGPL-3.0 | |
| crates/ml_themes/src/theme.rs | app/src/themes/theme.rs | 5bb7bcc6a | adapted | AGPL-3.0 | Mattermost theme kinds (the account's theme first, the default); a missing theme falls back to the default; no referral or image-generated (in-memory) themes, no cloud-sync portability checks, no terminal preview/prompt colors; custom theme paths relative to warp_core::paths::themes_dir |
| crates/ml_themes/src/default_themes.rs | app/src/themes/default_themes.rs | 5bb7bcc6a | adapted | AGPL-3.0 | referral themes removed |
| crates/ml_themes/src/settings.rs | app/src/settings/theme.rs | 5bb7bcc6a | adapted | AGPL-3.0 | settings never sync to a cloud |
| crates/ml_themes/src/appearance.rs | app/src/appearance.rs | 5bb7bcc6a | rewritten | AGPL-3.0 | font loading and theme refresh only, plus the account's theme; the previewed theme is kept as a kind, and an unsaved theme (creator, colour editor) as a theme; deleting a custom theme resets the settings that named it; no font settings, app icons or wasm events |
| crates/ml_themes/src/theme_chooser.rs | app/src/themes/theme_chooser.rs | 5bb7bcc6a | adapted | AGPL-3.0 | no telemetry, tips, referral themes, traffic lights or focus dimming; the creator's + button and the custom themes' delete button emit events for the host (M9 step 6), which shows the dialogs; reload button and themes-folder hint; follows the theme setting while open; a pencil on every theme opens MatterLite's colour editor (M9 step 6b); search field on ml_editor; chat preview from preview.rs; `open` replaces the workspace's mode/selection setup |
| crates/ml_themes/src/theme_creator.rs | app/src/themes/theme_creator.rs, `InMemoryThemeOptions` in app/src/themes/theme.rs | 5bb7bcc6a | adapted | AGPL-3.0 | the image is scaled down to 256 px before k-means; centroids converted straight to colours; `ImageThemeOptions` is not a theme kind; the accent is the colour furthest from the nearer of background and text (`pick_distinct_accent_color`; Warp's sum kept) (M9 step 6) |
| crates/ml_themes/src/theme_creator_tests.rs | app/src/themes/theme_creator_tests.rs | 5bb7bcc6a | adapted | AGPL-3.0 | a generated two-colour PNG instead of the jellyfish image; accent tests added |
| crates/ml_themes/src/theme_creator_dialog.rs | app/src/themes/theme_creator_body.rs, app/src/themes/theme_creator_modal.rs | 5bb7bcc6a | adapted | AGPL-3.0 | one view on ui_components' dialog; errors in the dialog instead of toasts; no telemetry; the name must not repeat a theme's; the YAML and the image get unique file names; the theme goes to the chooser's mode (M9 step 6) |
| crates/ml_themes/src/theme_files.rs | app/src/themes/theme_creator_body.rs (`write_theme`), app/src/themes/theme_deletion_body.rs (`delete_theme`) | 5bb7bcc6a | rewritten | AGPL-3.0 | writing a theme as YAML (an image in the themes folder as a relative path, a bundled image copied), unique names, deleting a theme with its image only when it lies in the themes folder (M9 step 6); saving the active theme (step 6c) |
| crates/ml_themes/src/custom_themes.rs | app/src/user_config/util.rs, app/src/user_config/native.rs | 5bb7bcc6a | adapted | AGPL-3.0 | theme-file loading only (`load_theme_configs`, file-name → theme name); no workflows, launch configs, tab configs or model routers |
| crates/ml_file_views/src/styles.rs | app/src/notebooks/editor/mod.rs, app/src/code/editor/view.rs | 5bb7bcc6a | adapted | AGPL-3.0 | `rich_text_styles`, the Markdown table style and `code_text_styles`; fixed font size instead of FontSettings; no empty-block placeholders |
| crates/ml_file_views/src/file_type.rs | app/src/util/openable_file_type.rs | 5bb7bcc6a | adapted | AGPL-3.0 | routing to MatterLite's viewer kinds (Markdown, notebook, code, text, image, external) with a size limit and a content check for unknown extensions; no editor-choice settings, layouts or shell-script detection |
| crates/ml_file_views/src/vim_model.rs | app/src/code/editor/model.rs (Vim operations of `CodeEditorModel`), app/src/util/link_detection.rs (`get_word_range_at_offset`) | 5bb7bcc6a | adapted | AGPL-3.0 | methods on `FileViewModel` (field names adapted); no Enter-mode smart indent or bracket expansion after the cursor |
| crates/ml_file_views/src/vim_handler.rs | app/src/code/editor/view/vim_handler.rs, Vim helpers of app/src/code/editor/view.rs | 5bb7bcc6a | adapted | AGPL-3.0 | `impl VimHandler for FileView`; search on the file view's find bar (`n`/`N` from the cursor, `*`/`#` jump when results arrive), `:` opens go to line; no LSP events; Vim input only while the view itself has focus |
| crates/ml_workspace/src/window_controls.rs | app/src/util/traffic_lights.rs, app/src/util/traffic_lights/windows/renderer.rs, app/src/util/traffic_lights/windows/renderer_state.rs | 5bb7bcc6a | adapted | AGPL-3.0 | which side and whether to draw, the Windows glyph buttons (Segoe Fluent Icons / MDL2 Assets, tried in that order instead of checking the Windows version) with drawn icons as fallback, round Linux buttons with drawn icons; actions through a callback instead of named root-view actions; no zoom scaling or fullscreen toggle |
| crates/ml_workspace/src/keybindings.rs | app/src/keyboard.rs, app/src/util/bindings.rs | 5bb7bcc6a | adapted | AGPL-3.0 | the keybindings.yaml format and loading; set/reset from `set_custom_keybinding` and `reset_keybinding_to_default`; reloaded when the file changes, a file that doesn't parse is never overwritten, default keys saved as no entry; labels, groups and the scope-aware conflict check are new (M9 step 5) |
| crates/ml_workspace/src/buttons.rs | app/src/ui_components/buttons.rs | 5bb7bcc6a | adapted | AGPL-3.0 | icon_button_with_color and its styles only |
| crates/ml_workspace/src/search_bar.rs | app/src/workspace/view/session_history.rs | 5bb7bcc6a | adapted | AGPL-3.0 | search field, toggle rendering, group separator and `Matcher` extracted into a reusable `SearchBarView`; toggles configurable per pane; block list, terminal and row code dropped |
| crates/ml_workspace/src/warp_import/session_history.rs | app/src/workspace/view/session_history.rs | 5bb7bcc6a | verbatim | AGPL-3.0 | not compiled; SearchBarView extracted into search_bar.rs; kept as the model for the History pane's rows |
| crates/ml_editor/src/EditorView.rs | app/src/editor/ (view, model, soft_wrap), app/src/settings/editor.rs, app/src/settings/select.rs, app/src/util/clipboard.rs, app/src/util/extensions.rs, app/src/terminal/grid_size_util.rs | 5bb7bcc6a | adapted | AGPL-3.0 | merged into one file (submodules inline); removed voice, AI context menu, image attachments, autosuggestions, command x-ray, smart select, folding actions, shared-session peers and remote CRDT ops; EditorSettings/SelectionSettings never sync; emacs-style ctrl bindings macOS-only; Warp's tests not ported; Vim mode restored in M6 step 12b (the hooks here, the rest in EditorView_vim.rs and model/vim_ops.rs) |
| crates/ml_editor/src/EditorView_vim.rs | app/src/editor/view/mod.rs (`impl VimHandler for EditorView`, the Vim helpers, `newline_before`/`newline_after`) | 5bb7bcc6a | adapted | AGPL-3.0 | no autosuggestions or command X-ray (`K` does nothing); `vim_status_label` for a parent's badge is new; Insert mode on focus |
| crates/ml_editor/src/model/vim_ops.rs | app/src/editor/view/model/mod.rs (Vim operations of `EditorModel`, the `Edits` hooks), app/src/editor/view/model/buffer/mod.rs (`get_word_nearest_to_point`) | 5bb7bcc6a | adapted | AGPL-3.0 | undo snapshots don't carry the Visual-mode tails |
| crates/ml_editor/src/vim_registers.rs | app/src/vim_registers.rs, Vim settings of app/src/settings/editor.rs | 5bb7bcc6a | adapted | AGPL-3.0 | `VimSettings` group of its own (unnamed register is the system clipboard by default); `mode_label` is new |
| crates/ml_logging/src/lib.rs | crates/warp_logging/src/rotation.rs | 5bb7bcc6a | rewritten | AGPL-3.0 | startup and in-session rotation, env_logger; no Sentry, crash recovery or log bundles |
| assets/async/jpg/ | app/assets/async/jpg/ | 5bb7bcc6a | verbatim | AGPL-3.0 | background images of the built-in themes (10 files) |
| assets/bundled/fonts/password.ttf | app/assets/bundled/fonts/password.ttf | 5bb7bcc6a | verbatim | AGPL-3.0 | password dots font |
| assets/bundled/fonts/hack/ | app/assets/bundled/fonts/hack/ | 5bb7bcc6a | verbatim | MIT | Hack font with its LICENSE.md; monospace font |
| assets/bundled/svg/ | app/assets/bundled/svg/ | 5bb7bcc6a | verbatim | AGPL-3.0 | only the icons MatterLite code references (44 files), plus file_type/ (10 file-type icons kept for the Files explorer) |
| assets/bundled/fonts/roboto/ | app/assets/bundled/fonts/roboto/ | 5bb7bcc6a | verbatim | Apache-2.0 | font files; LICENSE.txt included |

Rows with status `verbatim` differ from the reference only by the provenance header.

## Other third-party material

Not from Warp; kept under its own licence (texts in `LICENSE-APACHE` and
`crates/mm_emoji/data/LICENSE-emoji-datasource`).

| MatterLite path | Source | Version | License | Notes |
|---|---|---|---|---|
| assets/emoji/ | `emoji-datasource-google` (npm), `img/google/64/`: Google's Noto Emoji | 6.1.1 | Apache-2.0 | 3,300 images scaled to 32 px by `crates/mm_emoji/examples/generate.rs` |
| crates/mm_emoji/data/emoji.json | Mattermost webapp `webapp/channels/src/utils/emoji.json` (generated from `emoji-datasource` 6.1.1, MIT, with Mattermost's extra short names) | mattermost `5b9537164d` | Apache-2.0 (webapp), MIT (emoji-datasource) | trimmed to short names, code points, category and skin tone |
| crates/mm_emoji/src/lib.rs | Mattermost webapp `webapp/channels/src/utils/emoticons.tsx` (`emoticonPatterns`) | mattermost `5b9537164d` | Apache-2.0 | the emoticon table only, as data |
| crates/mm_render/src/system.rs | Mattermost webapp `webapp/channels/src/components/post_markdown/system_message_helpers.tsx` | mattermost `5b9537164d` | Apache-2.0 | the English system message wording only |
