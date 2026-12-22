# Moon

English | [简体中文](README.zh-CN.md)

Moon is a **local-first multi-agent workspace**. Create agents and rooms, mention an agent with `@name` to run it inside the room workspace, or hand the work to a moderator agent that decomposes, assigns, collects, and reviews it.

Moon runs as a **Tauri 2 desktop app with an in-process Rust backend**. All data stays on your machine.

[![CI](https://github.com/fishlikewater/moon/actions/workflows/ci.yml/badge.svg)](https://github.com/fishlikewater/moon/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

## Features

- **Room collaboration** — `@agent` triggers a run and replies stream over WebSocket. Runs in one room are serialized; multiple mentions execute in order. Markdown, reply quotes, reactions, member filters, and live run status.
- **Orchestration** — bind a task to a room and start orchestration. The moderator decomposes, assigns, collects, and reviews until the work is ready for acceptance, with pause/resume, a round limit, and a full timeline.
- **Discussions** — the moderator runs 2–5 members through speaking rounds with references and votes, then closes with a verdict when the round or message limit is reached.
- **Multiple harnesses** — built-in Moder Core (bundled for Windows x64, Linux x64, and Apple Silicon macOS), `zcode`, `codex`, and `fake` (local testing). Any local CLI that implements [Agent Client Protocol](https://agentclientprotocol.com/) can be registered as an `acp` harness, with model, session mode, and reasoning-level discovery.
- **Agents and sessions** — agents bind a persona, harness, model, and workspace. Sessions are isolated per room and agent, and can be reused, archived, deleted, or reviewed across rooms.
- **Tasks** — a cross-room board with status transitions, scheduled start, cancellation, and run history.
- **Local workspaces** — a room can bind multiple directories and every agent has its own workspace. Browse, preview, and download outputs from the file panel; attachments and images are stored with messages.
- **Observability** — every run records model, duration, token usage, tool calls, and live activity, with a dedicated run detail view and history.
- **Desktop experience** — light and dark themes, command palette, collapsible sidebar, and a responsive layout.

## Requirements

- **Windows 10/11 x64** with WebView2 (included in current Windows releases) for the prebuilt installer.
- **macOS 11+** on Apple Silicon (`aarch64`) or Intel (`x86_64`).
- **Linux x64** with WebKitGTK 4.1 (`libwebkit2gtk-4.1`), `libayatana-appindicator3`, and `librsvg2`; Ubuntu 22.04+ / Debian 12+.
- To build from source: Node.js >= 20.19, npm >= 10, and Rust stable.

## Installation

Download the latest release for your platform from [Releases](https://github.com/fishlikewater/moon/releases):

- Windows: `Moon_*_x64-setup.exe`
- macOS: `Moon_*_aarch64.dmg` (Apple Silicon) or `Moon_*_x64.dmg` (Intel)
- Linux: `Moon_*.AppImage` or `Moon_*.deb`

macOS builds without Developer ID signing are blocked by Gatekeeper on first launch: right-click the app and choose **Open**, or run `xattr -cr /Applications/Moon.app`. See [`docs/release-signing.md`](docs/release-signing.md) for the signing secrets used by CI.

Moon does not include model access. Install and sign in to at least one supported CLI (`zcode`, `codex`), or register an ACP-compatible CLI in the app.

Application data is stored in `~/.moon` in your home directory. When you upgrade from an older release, the first launch automatically migrates `moon.db` and session storage from the previous location (`%LOCALAPPDATA%\com.moon.workbench`); if the migration cannot complete, Moon blocks startup with manual migration instructions instead of silently starting empty.

Moon checks GitHub Releases for updates after launch and shows a non-blocking notice; open **Settings → Software update** to check manually, download, and restart into the new version. Update packages are signed with a Minisign key — if that private key is lost, existing installs must be reinstalled manually.

## Quick start

1. Create an agent and choose its harness, model, persona, and workspace.
2. Create a room, add members, and bind the workspace directories they should work in.
3. Mention an agent (`@name`) with your request, or switch the room to moderator mode and let the moderator plan and assign the work.

## Configuration

Most options live in **Settings** (`/settings`): default permission mode, discussion rounds, context budget and compaction, attachment limits, run timeout, theme, and harness binary paths.

The following environment variables are available for source builds and advanced setups:

| Variable | Default | Description |
| --- | --- | --- |
| `MOON_RUN_TIMEOUT_SECS` | `1800` | Per-run limit; `0` disables it. A value saved in Settings takes precedence. |
| `MOON_ZCODE_TRANSPORT` | `app-server` | zcode transport. Set to `cli` to fall back to the CLI. |
| `MOON_ACP_REGISTRY_URL` | Official registry | Override the ACP registry address. |
| `MOON_FRAME_RECORD_DIR` | unset | Directory for recorded harness protocol frames; recording is off when unset. |
| `MOON_FAKE_HARNESS` | unset | Desktop only. Set to `1` to route fake agents through the built-in fake adapter. |

### Manual approval

With a room's permission mode set to `auto`, zcode app-server and ACP agents pause before running a tool that needs authorization and show an approval card above the room composer: tool and risk, available options, and time left. The run continues once you choose; a timeout (300 seconds by default), a cancellation, or the end of the run is treated as a rejection, and the reason is written back to the harness.

- `plan` rejects side-effecting tools automatically and `full` allows them; neither shows a card.
- Time spent waiting for approval does not count toward the run timeout.
- Pending approvals live in memory only and expire when the run ends or the process restarts. Query `GET /api/rooms/{id}/runs/{run_id}/interactions` and submit `{interactionId, action: "select" | "cancel", optionId}` to the same path; unknown or already-resolved interactions return 409.
- codex does not take part in approval (`interactiveApproval: false` in its capability declaration).

### Frame recording and replay

Recording is off by default. Point `MOON_FRAME_RECORD_DIR` at a directory and every ACP (probe and run), zcode app-server and codex run writes UTF-8 NDJSON frames there. Each line is `{"seq":<n>,"dir":"out"|"in","frame":{...}}`: `out` is Moon → harness, `in` is harness → Moon. Recording is a side channel; write failures only log at debug level and never change a run.

`moon-replay` replays a fixture as the harness, so protocol tests need neither Node nor the real CLI:

```bash
cargo run --manifest-path server-rs/Cargo.toml --bin moon-replay -- \
  --fixture server-rs/tests/fixtures/frames/acp-basic.jsonl --protocol acp
```

It also reads `MOON_REPLAY_FIXTURE` and `MOON_REPLAY_PROTOCOL`. In `acp`/`zcode` mode it answers stdin requests by method, replays the recorded notifications, and rewrites response ids; in `codex` mode it prints the recorded stdout events. Fixtures live in `server-rs/tests/fixtures/frames/`, including `real-zcode-basic.jsonl` captured from a real zcode app-server run with credentials, provider endpoints, and local paths removed.

Regenerate the protocol fixtures, or capture a new real one:

```bash
cargo test -j 2 --manifest-path server-rs/Cargo.toml --test frame_recording -- --ignored write_protocol_fixtures
cargo test -j 2 --manifest-path server-rs/Cargo.toml --test real_frame_capture -- --ignored --nocapture
```

Real capture needs a signed-in zcode or codex CLI with available model quota; it uses a temporary workspace and a fixed short prompt.

### Local access token

The API only listens on loopback but still requires a local access token for every request. On startup Moon writes the actual port and a random token to `endpoint.json` in the data directory (`~/.moon` for the desktop app, `data/` under the repository for source builds). The desktop app injects the token into the page and the Vite dev proxy adds it to `/api` requests, so `npm run dev` needs no extra configuration. Calls made outside the app must send `Authorization: Bearer <token>`; `/api/health` stays public, and WebSocket upgrades use a one-time ticket from `POST /api/ws-ticket`.

## Development

```bash
npm install

npm run dev          # browser UI with HMR, API on :3000, Vite on :5173
npm run desktop:dev  # build the web UI and launch the Tauri window
npm run desktop:build # produce the installer for the host platform (NSIS/dmg/AppImage+deb)
npm test             # shared build + web tests
npm run test:rust    # Rust tests
```

Installers are written under `desktop/src-tauri/target/release/bundle/` (`nsis/` for Windows, `dmg/` for macOS, `appimage/` and `deb/` for Linux).

## Contributing

Issues and pull requests are welcome. Please keep behavior changes covered by tests and run `npm test` and `npm run test:rust` before opening a PR.

## License

[Apache License 2.0](LICENSE)
