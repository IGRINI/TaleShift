# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

TaleShift is a local-first AI game master (Windows-first, Rust 1.92 pinned in `rust-toolchain.toml`). Stack: Rust workspace backend (Axum + SSE, Tauri desktop shell), React/Vite frontend, and an optional Python sidecar for local RAG/STT/TTS/image inference. Internal names keep the legacy `gm-lab` / `gml-` / `GM_*` prefixes for compatibility with existing installs — do not rename them.

## Commands

```powershell
.\setup.cmd [-Profile Minimal|Rag|Voice|Images|Full] [-BuildProfile fast|release] [-BuildOnly|-SkipBuild|-VerifyOnly|-NonInteractive]
.\run.cmd                      # desktop app (uses the active setup build)
.\server.cmd start|status|restart|stop   # headless server, loopback by default

cargo run -p gml-app                # dev desktop
cargo run -p gml-app -- --server    # dev headless server
cargo test --workspace --locked
cargo test -p gml-orchestrator <test_name>   # single Rust test
cargo clippy --workspace && cargo fmt --check

cd web
npm ci
npm run dev                         # Vite dev server
npm test                            # node --test tests/*.test.js
node --test tests/turnRetry.test.js # single frontend test
npm run build                       # emits web/dist/index.html (single-file, via vite-plugin-singlefile)

cd sidecar
python -m unittest discover tests   # sidecar tests (unittest, no pytest)
```

`run.cmd` and `server.cmd` use the last successful setup build recorded in `target/taleshift-build.json`. After backend or `web/` changes run `.\setup.cmd -BuildOnly` for the incremental `fast` profile. Full setup defaults to `release`. Use `.\setup.cmd -BuildOnly -BuildProfile release` for distribution. The server serves `web/dist/index.html` and the Tauri shell embeds `web/dist` (`crates/gml-app/tauri.conf.json`), so build the web app before building/running `gml-app`.

Agents may rebuild the application and restart the local TaleShift server as needed for verification without asking for confirmation. Use the fast build for routine checks. If the server is running and a rebuild is needed, run `.\server.cmd stop`, then `.\setup.cmd -BuildOnly`, then `.\server.cmd start` after the build succeeds. Use `.\server.cmd restart` when only a restart is needed. Use a separate build or server instance only when the check requires isolation.

On Windows, start and restart the persistent server in the user's session outside the agent sandbox. A service session can serve HTTP while both VoiceStudio and Whisper fail to start. Preserve LAN mode with `.\server.cmd start -Lan` or `.\server.cmd restart -Lan` when it was enabled. Check `.\server.cmd status` and `/sidecar/status` after restarting.

## Git

The agent should create commits in this repository without asking for explicit permission (this overrides the global "no commits by default" rule). Make one commit per piece of work, with a short summary and notes in the description. Pushing, force-operations and history rewrites still require an explicit user request.

## Architecture

Data flow: React UI → Axum server (`gml-server`, SSE turn streaming) → orchestrator (GM + NPC agents) → LLM connector; state persists to SQLite; local inference goes through one Python sidecar on `127.0.0.1:8077`, started/stopped by the app (`gml-audio/src/sidecar.rs`, `sidecar/serve.py`).

Crate layers (`crates/`):
- `gml-types`, `gml-config` (env + runtime settings), `gml-prompts` (leaf/shared).
- `gml-prompts`: all prompts are Markdown templates in `prompts/**/*.prompt.md`, embedded at compile time into a MiniJinja catalog with strict undefined vars. Delimiters are `<< value >>`, `<% stmt %>`, `<# comment #>` (not `{{ }}`), so JSON examples stay literal. Prompt output is cache-prefix byte-stable — avoid incidental whitespace/ordering changes.
- `gml-world`, `gml-stories`, `gml-rag`, `gml-persistence`: world model/state/dice/canon, story catalog, per-world RAG, SQLite stores.
- `gml-llm`: provider-neutral connector SDK (`Backend` trait, connector registry, immutable `ModelBinding`). Providers are isolated crates: `gml-codex`, `gml-supergrok`, `gml-openai-compatible`, `gml-mock` (+ `gml-mock-server`). **Invariant** (see `docs/CONNECTOR_ARCHITECTURE.md`): each chat/architect history is bound to one connector for life; the model may only change within that connector; child clients (NPC/character/location) are created by the history's connector.
- `gml-agents`: GM/NPC/architect agents, tool definitions and guidance. `gml-orchestrator`: the turn loop (`turn.rs`), `Session`, tool dispatch, two-phase draft/commit, compaction, memory crystals. Turns are flattened into one event stream via an mpsc `Sink`.
- The campaign ruleset selects its GM instructions, tools, mechanical state and content catalog. New campaigns default to Narrative, with typed sheets and scoped facts in `gml-world/src/narrative`. DnD keeps its legacy snapshot format. See [module boundaries](docs/narrative-rules/08-platform-modules.md).
- `gml-audio`: STT/TTS client + sidecar process management. `gml-server`: HTTP API, SSE, TLS/share, payload shaping (large `lib.rs`). Per-chat generated visuals live in `gml-server/src/visuals/`: location art (the chat's own model acts as scene artist), character portraits, pictures of a character shown on request (the GM's `show_character_picture` tool queues them, the server draws them after the turn with the portrait as reference), and `POST /visuals/regenerate`; the turn persists visual requests alongside its story state. `background.rs` schedules independent work outside the chat lock, and `visuals/deferred.rs` renders with a separate client for each job and checks the source before publishing. The UI polls pending images and updates the original message. `gml-orchestrator/src/appearance.rs` still schedules appearance reviews. `visuals/references.rs::generate_picture` translates prompts to English and, for local generation, runs the `image_self_checks` loop (`visuals/critic.rs`: the chat's vision model rates the picture, rewrites prompts, best one is kept; `gml_llm::vision` carries images in user messages); the `image_style` setting is added to every picture prompt in one place (`generate_image_once`), and `DialogVisualAssets` in `gml-persistence` holds the results. `gml-app`: binary — Tauri desktop or `--server` mode, `server_control.rs` backs `server.cmd`.

Frontend (`web/src`): React 19 + Vite 8, i18next with `locales/{en,ru}` (both must stay in sync — `i18nCatalog.test.js` checks it); plain CSS files, `api.js` is the backend client; live-turn/timeline state in `liveTurnState.js`, `timelineStore.js`.

Sidecar (`sidecar/`): `serve.py` is a single FastAPI process; `models.json` pins model sources/revisions/checksums; `install_models.py` provisions them; `requirements-*.lock` are pinned environments (runtime, image, comfy). Image generation targets local ComfyUI (`image_generation.py`) or a Grok provider.

The dedicated development ComfyUI instance for TaleShift lives at `H:\TaleShift-Image\TaleShift-Image\ComfyUI` and listens on port `8189`. Under `user/default/workflows`, the `MiniMax-H3-Image` and `Qwen-Image-2.1` folders contain the source graphs `01 - Text to image` and `03 - Edit with multiple references`. P-Image-OSS shares the H3 family and has its own conditioning and sampling nodes. The project keeps editable templates and their portable API graphs in `sidecar/workflows/`. Read the selected instance's `/object_info` for current loader filenames, including additional model search paths. For live checks, keep test output outside the player's library.

Setup/runtime scripts: `setup.ps1` (+ `scripts/install_state.ps1`, `setup_inference.ps1`, `server_control.ps1`) are PowerShell-first; inference envs/models live in `%LOCALAPPDATA%\gm-lab\inference`, user data under `%APPDATA%\gm-lab`.

Tests/fixtures: `tests/reference/` holds golden fixtures (agents, persistence, prompts, RAG, dice) consumed by Rust golden tests (e.g. `crates/gml-agents/tests/golden.rs`); `tools/capture_*.py` captured them from the original Python implementation (not present in this repo), which the Rust crates are a byte-faithful port of. Treat fixture diffs as behavior changes.

## Configuration

`.env` (gitignored; template `.env.example`) drives `GM_*` and `IMAGE_*` settings. Server mode refuses a non-loopback `GM_HOST` and has no inbound auth. Docs in `docs/*_TZ.md` are design specs (Russian translations in `docs/ru`); `README.ru.md` and `sidecar/README.ru.md` mirror the English READMEs — update both together.
