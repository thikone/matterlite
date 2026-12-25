# MatterLite

A native Rust desktop client for [Mattermost](https://mattermost.com) servers, for
Windows x64, Linux x64 and macOS arm64. The UI is built on WarpUI, the GPU-rendered UI
framework from the [Warp](https://github.com/warpdotdev/warp) terminal.

Status: **M5, Sense**: on top of M4 (below), each chat is analysed locally into topic
segments and topics: **MapWrap**, a topic map, in place of the timeline scrollbar; topic
divider rows you can correct (split, merge, drag, rename, set the topic or label); the
History pane's **Outline** and **Calendar** (Week, Month, Year, All); per-chat label sets;
a bundled multilingual embedding model; and, if you allow it per chat, an OpenAI-compatible
or Anthropic language model for titles, labels and segments. The timeline has buttons to
the start of the day and of the segment of the message at the top.

M4, threads and reactions: login (with MFA) and stored accounts; chat tabs,
the Chats sidebar, the Ctrl/Cmd+K switcher; the channel view with Markdown, emoji and code
highlighting, older history as you scroll, a composer with drafts and the typing indicator;
post actions (edit, delete, save, pin, mark unread, copy) from a hover toolbar or the
right-click menu; reactions with an emoji picker; reply threads in the right panel or as
tabs; edit history; the Activity tab (threads, mentions, saved, drafts, scheduled); the
Channel tab (info, members, pinned) and the History pane with local and server search;
Warp's themes and the five Mattermost themes, following the account's theme; a reconnect
banner. Everything is cached locally, so it opens at once and works offline for reading.
Files and notifications come next (`docs/MatterLite.md` §18).

## Running

Download the archive for your platform from the releases (or a CI run's artifacts), unpack
it and start `matterlite` (`matterlite.exe` on Windows). The `data` folder next to it keeps
the settings, the cache and the logs, so the folder can live on a USB stick; delete `data` to
use your system's per-user folders instead. The builds aren't signed: Windows SmartScreen
asks once ("More info" › "Run anyway"), and on macOS remove the quarantine flag with
`xattr -d com.apple.quarantine matterlite`.

On macOS, `./install-macos.sh` in the unpacked folder optionally makes a `MatterLite.app` in
`/Applications` (or `--dir <folder>`), with a Dock icon and SSO logins that come back from the
browser by themselves. The installed app uses your per-user folders, not `data`; accounts and
settings from `data` aren't copied. Run the installer of a newer archive to update, and
`./uninstall-macos.sh` to remove the app.

To look at a copy of someone's `data` folder without touching its server, start it with
`MATTERLITE_OFFLINE=1`: MatterLite opens the cached account (also when its saved login
belongs to another computer), shows the chats and analyses them, and sends nothing; anything
that needs the server (sending, reactions, loading more) does nothing.

## Building

Requires the Rust toolchain pinned in `rust-toolchain.toml` (installed automatically by rustup).

```sh
cargo run -p matterlite
cargo run -p warpui --example list   # WarpUI smoke test
cargo run -p mm_cli -- https://chat.example.com bootstrap --login alice   # protocol harness
```

The topic analysis uses an embedding model and ONNX Runtime (about 135 MB with the
runtime) in `models/`, which isn't in git. Fetch the pinned, checksummed files once with
`script/fetch-models.sh` (or `script\fetch-models.ps1`). Without them MatterLite analyses
chats without a model. `MATTERLITE_MODELS` points at another folder. Settings › Sense sets
which chats use the model (each chat's mode, and the mode for new chats).

Portable archives (the same as the releases, with `models/`), into `dist/`:

```sh
script/build-portable.sh [v0.3.0]          # Linux x64, macOS arm64
script\build-portable.ps1 [-Tag v0.3.0]    # Windows x64 (PowerShell)
```

Without a tag the version is `v<crate version>-dev.<commit>`. Pushing a `v*` tag makes CI
build all three archives and publish them as a GitHub release.

Platform prerequisites:

- **Windows**: Visual Studio Build Tools (MSVC, Windows SDK).
- **macOS**: Xcode (Metal shader compiler via `xcrun metal`).
- **Linux**: `libx11-dev libxkbcommon-dev libwayland-dev libfontconfig-dev libdbus-1-dev`
  (fontconfig is loaded at runtime with dlopen) and a Vulkan or GL driver.

## License

MatterLite is licensed under the GNU Affero General Public License v3.0 only (`LICENSE`).
Code derived from Warp's `warpui` and `warpui_core` crates remains under the MIT license
(`LICENSE-MIT`). `PROVENANCE.md` lists every piece of code derived from Warp. The emoji images (Google's Noto Emoji)
and the emoji and emoticon data from the Mattermost webapp are under the Apache License 2.0
(`LICENSE-APACHE`); see `PROVENANCE.md`, "Other third-party material".
