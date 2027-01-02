# AGENTS.md - Operational Contract

Repo: `Oszkar/balanze` | Branch: `main` | Agents: Claude Code, Copilot, Gemini, Windsurf, Codex

This file is the source of truth for code-discipline rules. Architecture (state diagram, crate map, the twelve boundaries, IPC contract) lives in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md). Product scope and phasing live in [`docs/PRD.md`](docs/PRD.md).

## 0. Prime Rule: Clarify Before Acting

If requirements are ambiguous, incomplete, or conflicting: stop, ask targeted questions, propose 1-3 concrete interpretations, and either wait for confirmation OR proceed with the assumption stated explicitly, depending on impact.

**Calibration:**

- High-impact / hard-to-reverse (changes to `UsageEvent` / `Snapshot` schema, the IPC contract, the actor-model write boundary, the keychain wrapper, anything touching secrets, `settings.json` schema, new Tauri capabilities) → **wait**.
- Low-impact / reversible (a clippy fix, a unit test, a CSS tweak, a doc reword, a new tray menu item, a log-level adjustment, a non-breaking refactor inside a single module) → **state the assumption and proceed**.
- When in doubt, wait.

## 1. System Context

Balanze = a local-first desktop tray utility that consolidates personal AI usage tracking into one normalized view. Tauri 2 + Rust + Svelte 5. Currently targeting Windows 11 (x64) and macOS 15+ (Apple Silicon only - Intel macOS is excluded); later phases might add Ubuntu GNOME, Android, and a hosted wallboard. The canonical support matrix, including why Windows ships unsigned, is [`docs/PRD.md`](docs/PRD.md) "Supported platforms" - the shipped architectures are stated in exactly three places that must agree: that matrix, `release.yml`'s build matrices (the desktop `build` job and the `cli` job ship different architecture sets), and `deny.toml`'s `[graph].targets`, which carries the union of the two. Adding a target also widens the vetted dependency graph, so `cargo deny check` is part of that change - `deny.toml`'s `[graph]` comment records what the Linux triple actually surfaced (nothing: `unmaintained = "workspace"` already scopes out Tauri's transitive GTK3 chain) and what to do if a future advisory ever blocks the required check for a path that is never shipped.

Out of scope: full enterprise cost allocation, multi-seat observability, browser automation, monetization, cloud sync.

## 2. Engineering Principles

Apply at all times:

- **12-Factor App** - Config in env, stateless where possible, strict dev/prod parity.
- **DRY** - No duplication of domain logic. JSONL parsing happens in one crate; rolling-window math in one crate; etc.
- **YAGNI** - No speculative abstractions. The crate set is fixed (see `docs/ARCHITECTURE.md`); don't add a new crate because it "might be useful."
- **KISS** - Simplest viable implementation.
- **PoLP** - Least privilege always.
- **MVP Bias** - Ship fast, document tech debt, don't gold-plate, don't architect for imaginary scale.

Correctness > Cleverness · Security > Convenience · Simplicity > Flexibility · Precision > Agreeability

### 2.1 Project conventions

| Concern | Convention |
|---|---|
| Rust edition | 2024 (workspace). Migrated 2026-05-29. The former "Tauri 2 macros lag on edition 2024" pin was stale: it conflated Tauri **1.x** (still catching up - [tauri#10412](https://github.com/tauri-apps/tauri/issues/10412), backported only in [tauri#15207](https://github.com/tauri-apps/tauri/pull/15207), Apr 2026) with **2.x**, which fixed edition-2024 `Cargo.toml` parsing (`tauri-build`/`tauri-codegen` via `cargo_toml` ≥ 0.20) before the edition stabilized. Balanze is on Tauri 2 |
| Rust MSRV | 1.100.1 (workspace `Cargo.toml`). Local development, CI, and releases use the same version through `rust-toolchain.toml`. Verify toolchain bumps with `cargo check --workspace --locked`. |
| Workspace | Single Cargo workspace at repo root; `src-tauri` + `crates/*` are members; shared deps declared at workspace level |
| Logging | `tracing` (not `log`); see §3.2 for level discipline |
| Async | `tokio` everywhere; never block the runtime; never hold a `tokio::sync::Mutex` across an unrelated `.await`; Tauri commands that perform settings, keychain, subprocess, or statusline file I/O are async commands and move that work through `spawn_blocking` |
| Errors | `anyhow::Result<T>` at the app/glue boundary (`balanze_cli`, `src-tauri`). A library crate exposes its own `thiserror` enum when a consumer pattern-matches the variants or needs classification by type - e.g. `claude_parser` (schema drift), the IPC-file readers `claude_statusline::FileIoError` / `state_coordinator::SnapshotFileError` (consumers match `FileMissing` / `SchemaDrift`), `settings::SettingsError`, the provider clients. Keep variant surfaces minimal and path/content-safe (never embed secrets or file contents). No `.unwrap()` outside tests |
| Currency | `i64` micro-USD (1e-6 USD) internally. Never use `f64` for sums or threshold comparisons - and never to build a display string either: the `money` crate owns that, rounding the integer half away from zero to whole cents, or to ten-thousandths (`micro_usd_to_display_precise`) for the per-line-item breakdowns whose rows are routinely sub-cent. The float path is what disagreed with the frontend's `Intl.NumberFormat` at a half cent. Every rendered Rust surface calls `money`; the frontend mirrors the cent grain, and the `money` vectors in `tests/fixtures/presentation-policy.json` hold the two languages together. `f64` money remains only where a number is the deliverable (the `--json` DTO's dollar fields) or in maintainer-only `examples/` smokes |
| Cap unit | Tokens for the Claude subscription rolling-window cap; micro-USD for the OpenAI API cap. No synthetic-dollar pricing on the cap math path |
| Frontend | Svelte **5 runes** (`$state`, `$derived`, `$props`). SvelteKit with `adapter-static` in SPA mode. Vite 8. TypeScript strict. Env via `import.meta.env.VITE_*` |
| IPC contract | Frontend ↔ backend: only via the commands + events in `docs/ARCHITECTURE.md`. Adding to this surface needs a doc update first |
| Settings writes | Every production mutation resolves the settings file target and acquires its persistent sibling lock (target filename plus `.lock`) with a bounded timeout, reloads under that lock, applies field-level intent, atomically publishes, and releases. Never lock `settings.json` itself because atomic rename replaces its file identity. Symlink aliases share that lock among upgraded writers. Older binaries can still lock beside the alias. Read-only loads stay lock-free. This is a cooperative Balanze lock: manual editors and external writers are outside the guarantee and can still overwrite a committed update |
| CLI `--json` schema | Presentation DTO (`crates/balanze_cli/src/json_output.rs`) - see `docs/ARCHITECTURE.md` "IPC contract". Schema changes require updating that module's tests + `README.md` + `docs/ARCHITECTURE.md` |
| Watcher cadence | `Settings::oauth_poll_interval_secs` (default 300; serde-default 300 on absent key). The Anthropic poller clamps to `max(300, value)` and re-arms its interval when a poll *finishes*, so a poll whose retries outran the cadence is still followed by a full interval of quiet (a bare `tokio` interval would fire the overdue tick immediately). The OpenAI watcher may wake on that cadence, but every Costs request is independently governed by the durable 300-second gate in `openai_client` |
| Code style | `cargo fmt` defaults own Rust. Markdown has **no** column cap - never reflow a doc to hit a width. `prettier` not configured |
| Lint floor | `cargo clippy --workspace --all-targets -- -D warnings` passes; `bun run check` passes |
| Commits | Conventional Commits, enforced by a blocking `commit-msg` lefthook hook. `<type>(scope)?(!)?: subject`. Squash-merge lands the PR title on `main`, so PR titles must match - also CI-validated by `.github/workflows/pr-title.yml` |

## 3. Non-Negotiables

### 3.1 API politeness toward providers

The OpenAI Costs path has an internal machine-wide reservation gate because multiple Balanze processes can call the same provider endpoint. Anthropic remains caller-scheduled. Rules:

- OpenAI Costs endpoint: every caller (`status`, `export`, watcher, setup/doctor/Tauri validation, and statusline self-compose) goes through `openai_client`'s durable gate. The request identity is the exact API key plus normalized API base URL plus operation tag; disk stores only a fingerprint. The store is a bounded schema-versioned map with at most 8 identities, one short store-wide native lock on the persistent `openai-cost.store.lock` sibling, atomic publication, legacy single-entry migration, a legacy-visible owner marker with 10-second abandoned-marker recovery, and no network await while the lock is held. Native ownership never expires while its file handle is live; the lock file is never removed or replaced. Full machine-wide exclusion requires upgraded cooperating processes; older binaries receive best-effort statusline lease handoff only. OpenAI organization selection is not supported; the key's organization is the request scope.
- A granted OpenAI Costs attempt durably publishes `InFlight { started_at, token }` before HTTP and reserves the identity for exactly 300 seconds from `started_at`, on every path and for every outcome. Success, auth failure, 429, 5xx, transport failure, parse failure, caller cancellation, crash, and completion-publication failure do not shorten the reservation. There is no in-call OpenAI retry or backoff. Completion is token-checked so a late owner cannot overwrite a successor. Gate/store/lease failure fails closed with zero HTTP. An active reservation that crosses UTC month rollover still defers full-data callers until its 300 seconds expire; statusline alone may display a stale prior-month headline during that window.
- Anthropic Console cookie-paste (demoted 2026-05-19 to opt-in): if/when it lands, poll at most every 5 minutes; back off on 429 with exponential backoff (start 30s, cap 10 min).
- Claude JSONL: local file I/O - read **incrementally** via per-file byte cursor (`HashMap<PathBuf, FileCursor { byte_pos, mtime, size, identity, probe }>`). Full reads occur on initial ingestion and when a file contribution must be replaced; `refresh_now()` only re-emits the current snapshot and does not trigger parsing. Detect atomic replacements by platform file identity (device/inode on Unix, volume/file-index on Windows), truncations and same-size rewrites by mtime/size, and growing in-place rewrites that alter bounded probes of the committed prefix, then replace that file's owned event contribution before cross-file deduplication. A same-inode writer that preserves both probes while changing only unsampled committed bytes is indistinguishable from a normal append without rereading the entire prefix. Decode only newline-terminated byte prefixes so an incomplete UTF-8 codepoint parks the cursor; skip invalid complete UTF-8 records and advance so corruption cannot stall later appends. The live cache keeps the current UTC calendar month plus the preceding portion required by the five-hour window at month rollover, rebuilds its deduped `Arc<Vec<UsageEvent>>` only after a real file/file-count change, and reports the subscription-leverage estimate for the current calendar month. One-shot status and stateless export create a fresh `IncrementalParser` per invocation and read each file once with the same complete-record and corruption rules; export still reads full JSONL history.
- Tray icon repaint: driven by coordinator snapshot updates (the 60s safety poll is the idle floor - there is no separate fixed-cadence ticker), **deduped** by `(provider, fill, state, color, title, tooltip)` in the sink (`TauriSink`). Never call `tray.set_icon`/`set_title`/`set_tooltip` if their corresponding rendered target has not changed.
- HTTP retry/backoff: `anthropic_oauth` uses the `backoff` crate for idempotent GET retries on 429 + 5xx + transport. Its CLI caller passes `BackoffPolicy::fail_fast()` and its watcher caller passes `BackoffPolicy::standard()` (30s start, 10-min cap). `openai_client` does exactly one HTTP request for a granted Costs reservation and records the outcome for the rest of that reservation. Balanze never calls Anthropic's token-refresh endpoint.
- Statusline self-compose path: when `balanze-cli statusline` runs without a fresh `snapshot.json`, it asks `openai_client` for gated OpenAI costs with a short 3-second client timeout, but only when a configured line contains `{openai_cost}`. Otherwise the whole OpenAI leg is skipped, including key resolution, gate/cache I/O, lease acquisition, and HTTP. `statusline_render` is presentation-only and may render the gate's cached headline as stale while refresh is deferred; full cache ownership and the all-caller reservation invariant live in `openai_client` (see `docs/ARCHITECTURE.md` "OpenAI Costs gate"). The self-compose path never calls the Anthropic OAuth usage endpoint.

The OpenAI rules above intentionally replace the former watcher `BackoffPolicy::standard()` rule and the former statusline-only cache ownership rule. Durable reservation before HTTP makes a single fail-fast request the machine-wide invariant; this is an approved behavior change, not an interpretation of the prior contract.

### 3.2 Error handling & logging

**Errors:** `anyhow::Result<T>` at the app/glue boundary; no `.unwrap()` outside tests. Library crates use a per-crate `thiserror` enum where a consumer pattern-matches the variants or needs typed classification (`claude_parser` schema drift; the IPC-file readers' `FileMissing` / `SchemaDrift`; `settings`, `keychain`, the provider clients, etc.) - keep the variant surface minimal and path/content-safe. Tauri commands return `Result<T, String>` derived from `anyhow::Error::to_string()`. Long-running tasks must be supervised (retained `JoinHandle` + `tokio::select!`). Retried external I/O uses exponential backoff via the `backoff` crate; the OpenAI Costs gate is the deliberate no-retry exception described in §3.1. Never tight-loop on failure. IPC-boundary errors surface to the UI as the `degraded_state` event.

**Live settings transitions:** every settings command persists and live-applies as one serialized unit, so live settings can never be older than `settings.json` - the settings file lock orders the disk writes but is released at commit, which on its own lets two concurrent commands reach the supervisor in the opposite order. The Tauri settings supervisor owns a monotonically increasing watcher generation. For provider-enable, polling-cadence, or credential changes, it cancels and joins every task in the old generation, applies `SettingsChanged { generation }` through the coordinator, spawns the new generation, and only then acknowledges the command. Presentation-only and no-op settings updates apply through the same coordinator acknowledgment with the existing generation, preserving poll schedules, retry state, credential cooldowns, and incremental parsing state. They do not shorten an outstanding supervisor restart backoff. Key set/clear commands explicitly request replacement even when provider flags are unchanged. Every watcher-originated provider update carries its generation; the coordinator rejects stale generations. This acknowledgment is part of the settings command contract and is never best-effort.

**Logging (`tracing` crate):**

| Level | Use for |
|---|---|
| `error` | Operator must look - supervisor exits, persistent keychain failures, repeated parse errors after schema drift |
| `warn` | Recoverable but worth noticing - OpenAI 429/deferred poll, watcher restart, atomic-rewrite cursor invalidation, dropped state-coordinator mpsc message |
| `info` | Normal lifecycle - app start, first JSONL parse complete, OpenAI tile populated, settings saved, window-reset transition observed |
| `debug` | Per-event detail - individual JSONL line parsed, state-coordinator message handled, window pace recomputed |
| `trace` | Raw frame dumps; almost never enabled |

Default level: `INFO` for app modules, `WARN` for the parser (DEBUG-per-file JSONL parsing is gated behind `BALANZE_LOG=debug,balanze::claude_parser=trace`). Both binaries emit to stderr and, when a data directory is resolvable, to a daily-rotating file under `<data_dir>/logs/` via `tracing-appender` (`Rotation::DAILY`, `max_log_files(3)` - a 3-day retention window, not a byte cap; `tracing-appender`'s rolling writer only rotates by time). Don't log secrets at any level. Periodic logs cap at one line per N minutes; never one-per-event at info level.

### 3.3 Legal context

Balanze reads (1) the user's own local Claude JSONL at `~/.claude/projects/**/*.jsonl`, (2) OpenAI's documented Admin billing API (`/v1/organization/costs`, the monthly Costs endpoint), and (3) optionally the Anthropic Console cookie-paste (opt-in only - if and when it lands, scraped data is `DataSource::AnthropicConsoleScrape` with `Confidence::Estimated` and the user is informed it may break).

Personal use only. Not affiliated with Anthropic or OpenAI. If a provider revokes access or breaks a scrape, degrade gracefully (mark data stale).

### 3.4 Secret hygiene

Secrets in scope: user-supplied OpenAI API keys, plus read access to Claude Code's OAuth tokens. On Windows and older macOS/Linux installs those live in a file (`~/.claude/.credentials.json`, or `~/.config/claude/.credentials.json` on newer installs); recent Claude Code on macOS stores them in the login Keychain (generic password, service `"Claude Code-credentials"`) instead.

- **Storage.** OpenAI keys live in the OS keychain via `keyring-core` plus the OS-native store crates (`windows-native-keyring-store` / `apple-native-keyring-store`), registered once at startup by `keychain::init_default_store`. The Claude OAuth credential is Claude Code's; Balanze reads it in place and never copies or modifies it. Neither secret is ever written to disk in plaintext by Balanze. `.env` is gitignored and not loaded - non-secret config goes through `directories::ProjectDirs`, env-var overrides are documented in CLI help (`BALANZE_OPENAI_KEY`, `BALANZE_LOG`).
- **Logging.** Never log any secret at any level. The only acceptable display surface outside the settings UI's masked input is a redacted form (`sk-...45 (len=51)`) in a hypothetical debug "show config" command. The settings UI's API-key input is `type="password"`. File paths (and their existence) are loggable at INFO; their contents are not. Untrusted text that can reach `Display` or logs goes through the `redact` crate.
- **Diagnostics bundle.** `logging::diagnostics` copies only `balanze-*.log` and `snapshot.json`, redacted through `redact`, into a local folder; settings, credentials, the OpenAI cost store, and Claude/Codex session files (`~/.claude`, `~/.codex`) are never included. Nothing is uploaded.
- **Single reader.** `anthropic_oauth` is the only crate that reads Claude Code's OAuth credential. Every credential representation belongs to Claude Code and is strictly **read-only** to Balanze: file sources are re-read each poll to observe Claude Code's atomic replacements, while the macOS login Keychain source is cached while valid to avoid repeated access prompts. A 401 triggers one re-read and a retry only if Claude Code rotated the bearer during the poll; an expired or still-rejected Keychain credential enters a 30-minute terminal cooldown before another Keychain read. Balanze never exchanges the rotating refresh token, writes, mirrors, persists, or backs up credential contents. An expired or rejected credential surfaces `OAuthError::CredentialExpiredReadOnly` ("re-run `claude login`"). The Keychain read shells out to `/usr/bin/security` (no new dep, keeps `keychain` the sole keyring-importing crate). A future explicit file-refresh opt-in is tracked in [#186](https://github.com/Oszkar/balanze/issues/186); it requires separate settings-schema and secret-boundary review.
- **Pre-commit scan.** A lefthook pre-commit hook (`scripts/check-secrets.mjs`) scans staged content for key-shaped strings (OpenAI `sk-...` keys, `BALANZE_OPENAI_KEY` literals, high-entropy assignments) and blocks `.env` files outright.
- **Surface discipline.** New secrets require a clear rotation path and a "credential unavailable / expired" degraded path (the source's `Snapshot::*_error` slot + the `degraded_state` event, or `StateMsg::SourceUnavailable` when absence is a neutral not-configured state) before they're added. If a user-supplied key leaks, the user rotates at the provider. If a Claude OAuth token leaks, the user re-runs `claude login`. Balanze stores no audit trail of historical credentials.

### 3.5. Misc.

- DO NOT use em-dashes (-), use regular hyphens (-) instead including in code, PR descriptions, everywhere.
- DO NOT use the Unicode ellipsis character at the end of sentences, use three periods (...) instead.
- Avoid exposing project management jargon, task IDs, etc. into commit messages, PR titles, and publicly facing content (UI, changelog, etc.)
- Soft wrapping is highly desired in Markdown. Don't constrain text to a certain number of characters in a line.

## 4. Architecture

Claude cache-write accounting retains the aggregate token count plus an optional 5-minute/1-hour breakdown in `UsageEvent`. The parser validates their sum; token-cap math counts the aggregate once. Cost math uses the bundled 5-minute price and the documented 2x base-input price for 1-hour writes, falling back to 5-minute pricing for legacy records.

Anthropic quota freshness uses source timestamps (900-second inclusive age ceiling, no future timestamps), passed resets (`now > resets_at`), and source errors. Prefer fresh statusline, then fresh OAuth; retain stale OAuth when available, otherwise stale statusline, with a stale label and no pace. Idle refresh records degradation through the existing error slots without advancing source timestamps. Rust and TypeScript presentation policies must agree.

One-shot `status` applies the live provider gates before source I/O: `anthropic_enabled` gates OAuth only, `codex_enabled` gates Codex reads, and `openai_enabled` or a non-empty `BALANZE_OPENAI_KEY` gates OpenAI billing. Local Claude JSONL and statusline reads remain enabled. The composer shares statusline freshness, quota selection, and pace derivation with `state_coordinator`; missing OAuth credentials use the existing neutral unavailable marker. Export's explicit historical reads remain independent of status gates.

Statusline replacement preserves the displaced-command backup when a failed write may have published. Rollback is allowed only after rereading Claude settings confirms the original command is still installed; a reread failure retains the backup and surfaces the write error.

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) - data-flow diagram, crate map, the twelve numbered boundaries, IPC contract, error/degraded-state discipline.

When the architecture changes, update both files in lockstep along with `README.md` and `docs/PRD.md`. They share the boundary list and the IPC contract; drift between them is the most common doc bug.

Quota labels are presentation-only: known Anthropic keys use canonical compact labels (`5h`, `7d-opus`) or expanded labels (`5-hour`, `7-day Opus`), while unknown keys retain their supplied label. Codex uses `5h`, `7d`, or `window` for unclassified durations. Rust shares Anthropic labels through `window` and Codex labels through `codex_local::WindowKind`; TypeScript mirrors the policy against `tests/fixtures/presentation-policy.json`. Statusline and tray adapters retain the selected label with its percentage through fallback. Source labels and serialized schemas remain unchanged.

Anthropic compact selection retains the first 5-hour window and the highest-utilization non-5-hour window, comparing raw percentages and keeping the first tie. The tray weekly preference separately selects only `seven_day` and `seven_day_*` windows. Rust selection lives in `window`, snapshot source and stale state are assembled by `state_coordinator`, and TypeScript mirrors selection against the shared presentation fixtures. The live statusline selects directly from its own payload.

## 5. Quick Start for Agents

### Every task

1. Identify the correct crate / layer (see `docs/ARCHITECTURE.md`).
2. List invariants affected by your change (which boundary, which conventions in §2.1).
3. Implement the smallest safe diff that fixes the root cause.
4. Validate (see §6).
5. If ambiguous → ask targeted questions early.
6. Use context7 MCP for looking up Tauri / Svelte / crate docs and verifying external library signatures (Tauri 2's v1→v2 migration left a lot of stale docs in the wild).

Avoid drive-by refactors.

### Local dev (for agents that can run commands)

Preferred loop (`just` recipes wrap the raw commands below):

```bash
just check                       # rustfmt + clippy -D warnings + svelte-check + cargo deny
just test                        # cargo-nextest + vitest
just dev                         # run the desktop app
```

Raw commands (what the recipes run, plus extras):

```bash
# Run the desktop app:
bun run tauri dev

# Subsystem checks (fast feedback):
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace    # or: cargo test --workspace
bun run check                    # svelte-check + tsc

# Release build:
bun run tauri build              # produces MSI/NSIS on Win, DMG/app on Mac
```

Hot-reload: `bun run tauri dev` hot-reloads the Svelte frontend on save. The Rust backend does **not** - restart manually. For tight Rust iteration use `cargo watch -x 'check --workspace'` in a side terminal.

### Code lookup with gbrain (optional, local)

If the `gbrain` CLI is installed and this repo is indexed, use it where it beats grep:

- What calls this, or what would a change affect: `gbrain code-callers <symbol>` / `gbrain code-callees <symbol>`
- Finding code when you don't know its name: `gbrain search "<terms>"`
- Why something was designed this way: `gbrain search "<terms>" --source gstack-artifacts-oszka`

Use grep for exact strings, regex and file globs. Use the CLI for call-graph lookups; the MCP versions can be blocked for agents. `.gbrain-source` selects this repo's index; a worktree without that file needs `--source <id>` (see `gbrain sources list`). The index can lag or reflect another branch, so confirm against the actual files before editing. If gbrain is unavailable, carry on without it.

## 6. Validation Matrix

Before claiming work is done:

| Change touches | Required gates |
|---|---|
| Any `**/*.rs` in workspace | `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo nextest run --workspace`, `cargo fmt --all -- --check` |
| Any crate's logic | That crate's own tests stay green **and** you add/extend a test for the specific invariant you changed. For pure crates (`window`, `claude_cost`): write the test **before** the impl change. Don't weaken an assertion to make it pass - see §7 |
| `crates/claude_parser/**` | + documented failure modes still pass (file missing / partial final line / schema drift / empty / permission denied) + real-data smoke (`cargo run -p claude_parser --example claude_parser_smoke`) |
| `crates/keychain/**` | + run the `#[ignore]`'d real-keychain smoke **manually on each OS before tagging a release** - cross-OS keychain in CI is unreliable, so CI green ≠ keychain works |
| `crates/{anthropic_oauth,openai_client}/**` | + the wiremock suite; manual check against the real endpoint on the dev machine |
| `src-tauri/src/**/*.rs` | + `bun run tauri dev` smoke (tray icon appears, click opens window, Quit exits cleanly) |
| `src-tauri/tauri.conf.json` | + `bun run tauri build --no-bundle` succeeds (validates config without the slow bundle) |
| `src/**/*.{svelte,ts}` | `bun run check`; visually verify in `bun run tauri dev` |
| Workspace `Cargo.toml` | `cargo check --workspace`; `cargo tree --workspace --duplicates` if you added a dep |
| `.github/workflows/*.yml` | YAML lints clean; for `release.yml`, trigger via `workflow_dispatch` after merge before tagging |

`cargo clippy -D warnings` is **strict**. CI enforces it. Don't add `#[allow]` to silence lints unless there's a documented technical reason in a comment immediately above.

**CI coverage split (deliberate, not an oversight).** The always-on per-PR gate is the `linux` job: rustfmt, clippy, nextest, and svelte-check for the workspace **minus `src-tauri`** (which needs GTK/WebKit deps the fast path doesn't install). `src-tauri` clippy and the full Windows/macOS test runs (keychain, IncrementalParser mtime quirks) fire only on the weekly schedule and on manual `workflow_dispatch`. So a green PR does **not** by itself certify `src-tauri` lints or platform-specific behavior - run the local validation matrix, or fire `cross-platform` from the Actions UI, before tagging a release. Required status checks on `main`: `linux`, `cargo-deny`, `conventional-commit title`.

**If unable to run:** state the exact command and request output from a human. Don't claim the work is done.

## 7. Test Discipline

- Run the smallest meaningful set first; expand based on risk.
- Don't weaken assertions or modify tests without invariant reasoning.
- If you find unrelated failures, call them out separately with evidence.
- Tests encode invariants - treat them accordingly.
- **When you change a load-bearing pure function, add a test before changing the implementation.**

### Where tests live

- **Unit tests:** inline `#[cfg(test)] mod tests` in each crate's `src/`. `cargo nextest run --workspace` is the gate (plain `cargo test --workspace` works too).
- **Integration:** `crates/<crate>/tests/` - `anthropic_oauth` / `openai_client` use `wiremock`; `balanze_cli/tests/integration_4quadrant.rs` is the end-to-end composition test against committed fixtures with a fixed `now`.
- **Real-data smokes:** `cargo run -p <crate> --example <name>` against the developer's actual `~/.claude` / `~/.codex` - not run in CI; maintainer runs them before tagging.
- **`#[ignore]`'d:** the real-keychain smoke (`keychain`) and the macOS Keychain credential read (`anthropic_oauth`). CI keychain access is unreliable; run these manually per §6.

## 8. Change Control

**Ask before:** schema changes (`UsageEvent`, `Snapshot`, `Settings`, IPC contract), new crate dependencies, invariant changes, cross-crate refactors, touching the actor-model write boundary, adding a new `Snapshot` error/unavailable slot or `StateMsg` variant, expanding the secrets surface, adding a new Tauri capability.

**Document:** assumptions, trade-offs, tech debt. Load-bearing tech debt lands as a plain `// TODO:` with a one-line note on the eventual fix. Keep code comments free of ephemeral project/release nomenclature (release/version tags like `v0.2`, track/phase/milestone labels, spike references) - that framing belongs in the PRD and the changelog, not in the code; durable spec cross-references (e.g. `AGENTS.md §3.1`) are fine.

**Tests:** add tests when behavior changes or fixes could regress. Tests encode intent and invariants. Don't relax assertions to make things green.

**Branch & push:**

- `main` is the only protected branch. Never force-push to it.
- Protection is enforced by a repository ruleset on `main`: changes land via PR only, with required status checks (`linux`, `cargo-deny`, `conventional-commit title`); branch deletion and non-fast-forward pushes are blocked.
- Branch naming: `fix/...`, `feat/...`, `docs/...`, `chore/...`. One PR per branch.
- `git push --force-with-lease` is acceptable on feature branches; `git push --force` is not.
- **Never use `--no-verify`** to skip git hooks or `--no-gpg-sign` to skip signing. If a hook fails, fix the issue.
- PRs go through review before merge. Squash-merge by default.

**If you change architecture, update all docs as needed:** `README.md`, `AGENTS.md`, `docs/ARCHITECTURE.md`, `docs/PRD.md`.

## 9. Communication

- Be concise. Short bullets, concrete next steps.
- Ask targeted questions early when requirements are ambiguous.
- Present 1-3 options with trade-offs when decisions are needed.
- Push back on: security risk, architectural violations, overengineering, premature scope expansion.
- Be correct first, agreeable second.
- Don't add busywork (summary docs, status reports, recap Markdown) unless explicitly asked.
- Persist until the task is complete or genuinely blocked; if blocked, state what you tried and what you need.

## Tray presentation settings

Tray preferences include `tray: { mode: "separate" | "combined", show_percentages: boolean, window: "highest" | "five_hour" | "weekly" }` in settings and the existing `get_settings` / field-level `set_settings` IPC. Missing fields default to separate mode, percentages off, and highest utilization; settings version remains 2. Separate mode owns a Claude item and an optional Codex item; combined mode owns one item for the highest available selected value. Fixed selections never silently fall back to another window. macOS uses Cla/Cdx titles with optional percentages; Windows renders A/O beside vertical fill bars and keeps exact percentages in tooltips. Each item opens the same popover at its click position and offers Open, Save Diagnostics..., and Quit.

The coordinator notifies the sink of committed settings before the corresponding snapshot repaint and acknowledgment, through a default `Sink::on_settings` hook forwarded by the durability wrapper. No Snapshot or StateMsg schema changes. Error-only snapshot notifications repaint quota from the actual updated snapshot without duplicating frontend usage events; `on_degraded` emits the error event only. Healthy selected quota fallbacks remain healthy despite unrelated source errors. Billing and activity failures remain visible in the popover. Repaint equality includes provider identity, fill, state, title, and tooltip, with per-property OS success tracking and bounded retries. Native tray changes stay behind the painter worker. Tray removal and the final handle drop execute on the main thread; the painter waits for completion before caching removal or processing the next target.
