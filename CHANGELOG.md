# Changelog

All notable changes to Balanze are documented here.

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow [SemVer](https://semver.org/spec/v2.0.0.html). Pre-1.0 - minor bumps may break; patch bumps are fixes only.

## [Unreleased]

## [0.6.0] - Glanceable tray & menu bar - 2027-01-02

### Added

- **Separate Claude and Codex tray indicators.** Each provider has its own utilization bar, with an optional combined indicator showing the higher one. macOS uses compact Cla/Cdx labels and optional percentages; Windows uses A/O identities beside the bars. Quota degradation affects the relevant provider without obscuring healthy fallback data.
- **Choose which quota window the tray tracks.** Highest utilization is the default; 5-hour and weekly are also available. If a provider lacks the selected window, its quota appears unavailable instead of silently switching to another window.
- **Save Diagnostics... in the tray menu.** It writes a local folder with recent Balanze logs, the current snapshot, and a README, then reveals it. API keys and Bearer tokens are redacted; settings, credentials, and Claude or Codex session files are never included. Nothing is uploaded.

### Changed

- **The settings panel is simpler.** Tray preferences come first, provider controls are grouped under Usage sources, and the Claude Code status line and OpenAI key controls expand on demand. Closing an unfinished key edit clears the input.
- **The bundled Claude prices use the 2027-01-02 LiteLLM snapshot.** Opus 5.6, Sonnet 5.6, Fable 5.2, and Mythos 5.2 usage now counts toward the leverage estimate. No existing rates changed.
- Status line replacement now refuses a `statusLine` entry it does not recognize, instead of overwriting it without a backup.
- Building Balanze from source now requires Rust 1.100.1 or newer.

### Fixed

- **Changing the Claude Code status line preserves its other options.** Settings such as `padding` survive replacement and restoration. If Claude settings change while Balanze is editing them, the detected conflict asks you to retry instead of overwriting the other edit.
- **Settings from a newer Balanze schema are no longer overwritten.** Updates are refused before the settings file, keychain, or Claude settings change.
- **Symlinked settings files share one lock with their target.** Concurrent upgraded Balanze processes can no longer overwrite each other's changes through different paths.
- **Saved settings apply even when crash durability cannot be confirmed.** The desktop app uses the published values and reports the warning.
- **Invalid text in a Codex session no longer hides valid quota.** Damaged records are skipped individually, and an older session can be used when needed.
- **An unreadable OpenAI cost store now explains what to do.** The error distinguishes a corrupt file from an unsupported version; the file is preserved and no request is sent.
- Malformed Claude credentials report the kind of JSON error and its location without showing the contents.
- Grid quota colors stay tied to the displayed window, and stale Codex quota no longer shows an elapsed-time marker.
- Settings controls reconcile with saved values after errors, including failures after the disk write. A failed reread offers a reload action instead of displaying an unconfirmed preference.

## [0.5.4] - Window consistency & maintenance - 2026-10-21

### Added

- **Codex credits balance.** The popover (Grid and Cards) and `status --sections` show your remaining Codex credits, for example `62,500 credits`, and `status --json` exposes them under `codex_quota.credits`. The line is hidden when there is no balance.

### Changed

- **CLI JSON output advances to schema version 3.** The new nullable `codex_quota.credits` object carries the credits balance. Consumers that reject unknown schema versions must accept version 3 before upgrading; all version 2 fields keep their names and types.
- **Quota window labels agree across surfaces.** Known Anthropic windows use compact labels such as `5h` and `7d-opus`, or expanded labels such as `5-hour` and `7-day Opus`.
- **The bundled Claude prices use the 2026-10-15 LiteLLM snapshot.** Opus 5.5, Sonnet 5.5, and Haiku 5.5 are priced, including Haiku 5.5's higher rates above 100,000 prompt tokens. Historical model prices are retained.
- **Stale quota keeps its utilization color in CLI status.** A separate marker identifies stale or failing sources. The tray uses a distinct violet ring for degradation, and `watch` now colors its pace line with the same verdict as compact status.

### Fixed

- **Codex credits balances were silently dropped.** The provider reports the balance as a decimal string (`"62500.0000000000"`), which the integer parse rejected.
- **Selected window labels stay paired with their percentages.** Model-specific Anthropic limits and unknown Codex durations retain their identities in Grid, tray tooltips, and statusline fallback instead of being mislabeled as a generic weekly limit.
- **Codex documentation and tooltips explain plan-dependent windows.** Weekly-only plans no longer receive a tooltip claiming a five-hour window.

### Security

- **TLS certificate validation rejects distrusted emSign intermediates.** `rustls-webpki` is updated to 0.103.16 for RUSTSEC-2026-0382, and `webpki-roots` to 1.0.10 for RUSTSEC-2026-0381. These updates reject affected certificate paths and remove the distrusted root from the bundled trust store.
- **rustls is updated to 0.23.46** for RUSTSEC-2026-0346, RUSTSEC-2026-0347, RUSTSEC-2026-0348, and RUSTSEC-2026-0349.

## [0.5.3] - Hardening - 2026-10-09

No new surface: the same numbers, made trustworthy. Every surface now agrees on which quota source wins, when it is stale, and how money rounds; the leverage estimate stops dropping output tokens and mispricing one-hour cache writes; concurrent Balanze processes can no longer multiply OpenAI requests or overwrite each other's settings; and the CLI's exit codes and CSV now say what the documentation says they do. Upgrade every running copy - the desktop app and any CLI on your PATH - to get the machine-wide guarantees.

### Added

- **Pace now follows the active Anthropic quota source.** Fresh Claude statusline limits provide elapsed-window pace across the tray popover, compact CLI, and TUI, with OAuth used as a whole-source fallback when statusline data is unavailable or ineligible.
- **The desktop leverage box shows how much of your usage was priced.** Priced-event coverage and any model names missing from the bundled price table are listed; a partial total is labeled as partial, all-unpriced usage reads as unavailable, and a priced zero still shows $0.00.
- **`watch` honors the global flags it already accepted.** `--quiet` suppresses the display and the shutdown message (explicit `--json` still streams), `--no-color` and a non-empty `NO_COLOR` disable TUI colors, and on exit the final snapshot gets the same exit classification as `status`, including `--strict`.

### Changed

- **CLI JSON output advances to schema version 2.** The new nullable `claude_oauth_unavailable` field distinguishes "Claude Code not installed" from cold start. Consumers that reject unknown schema versions must add version 2 before upgrading; all version 1 fields keep their existing names and types.
- **Atomic-write guarantees now match each supported platform.** Unix publishes remain crash-durable through the parent-directory sync, while Windows is documented as atomic old-or-new publication with the newest successful write still at risk during power loss.
- **CSV export gains a 13th `partial` column.** `true` or `false` on OpenAI rows, empty on Claude rows. A truncated OpenAI month also warns on stderr, even under `--quiet`, and exits 5 under `--strict`. Consumers that index columns by position are unaffected; ones that assert the exact header need the new name.
- **The bundled Claude price table is refreshed to the 2026-09-16 LiteLLM snapshot.** Opus 5, Fable 5.1, and the Mythos models are added, historical entries are retained, and Sonnet 5 is corrected to its permanent $2 / $10 per million input / output rates.
- **One-hour cache writes are priced at their own rate.** Claude JSONL separates 5-minute and 1-hour cache writes; the leverage estimate previously charged both at the 5-minute rate. One-hour writes now use the documented 2x base-input price, older records without the breakdown keep the 5-minute estimate, and token totals still count cache writes once.
- **Money rounds the same way on every surface.** Amounts round to whole cents, half away from zero, from the integer micro-dollar value. The popover previously showed $1.01 where the CLI and statusline showed $1.00 for the same half-cent amount. Thousands separators remain surface-specific.
- **The popover pace tooltip is gone.** The elapsed tick on the usage bar already says whether you are ahead of or behind linear pace; screen readers now get the measured used and elapsed percentages instead of the tooltip text.

### Fixed

- **Zero-token placeholder turns no longer make the leverage estimate look partial.** Claude Code writes `<synthetic>` turns with no tokens. They cost nothing at any price, but the new coverage display counted them as unpriced and reported `<synthetic>` as a missing price on the desktop and in `status --sections`. A model is now reported as missing only when it carried usage.
- **Completed Claude usage replaces an earlier partial record.** Claude Code can append a final usage record after a partial one with the same message and request IDs. Keeping the first record discarded output tokens; the record with the greatest cumulative output now wins, and duplicates are never summed.
- **Anthropic quota is marked stale when it is no longer trustworthy.** A source older than 15 minutes, carrying a future timestamp, past its reported reset, or in error no longer reads as current. Fresh statusline wins, then fresh OAuth; when neither is fresh the last values stay visible with a stale label and no pace. The CLI, tray, and both popover layouts apply the same rule.
- **Popover quota cells react to a failing source.** An OAuth failure that arrived without new usage data updated the warning banner but left the quota cell looking fresh. The cell now shows the error until the next successful update clears it.
- **The statusline marks a retained stale Codex window.** A fresh 5-hour value merged over a week-old weekly value rendered both without the warning marker. One stale window now marks the pair.
- **`export` uses the documented auth and network exit codes.** A rejected OpenAI key exits 3 and an unreachable provider exits 4, as the exit-code table already promised; both previously exited 1. A local Claude JSONL read failure still exits 1.
- **One-shot `status` and `export` keep the valid records of a damaged JSONL file.** A malformed or unfinished record could make them discard the whole file while the tray and `watch` kept the rest. `status` also now respects the provider toggles before any I/O and uses fresh statusline quota, naming the selected source in its output.
- **Settings changes from the desktop app and the CLI no longer overwrite each other.** Every change takes a shared lock with a bounded wait, reloads the latest file, and applies only the fields it meant to change. Two desktop settings commands in flight also reach the live watchers in the order they were saved, so an older value can no longer win. Manual edits and other programs are outside the lock.
- **A partial tray repaint cannot leave the wrong icon behind.** After the operating system accepted only some properties of a repaint, a change back to the previous state was treated as already painted. Repaints now compare against what the OS actually holds.
- **A slow Anthropic poll is followed by a full quiet interval.** A poll whose retries outlasted the cadence was followed immediately by the next request. The interval now restarts when a poll finishes.
- **Provider and parser boundaries are stricter.** `Retry-After` can no longer shorten the configured backoff floor, malformed Codex windows are reported as schema drift rather than shown, Claude project roots added or removed at runtime are picked up, and directory discovery does not follow Windows junctions out of the tree or into cycles.
- **An oversized popover scrolls instead of clipping.**
- **OpenAI reservations now use an OS lock instead of candidate election.** Concurrent upgraded processes cannot both reserve the same request, including when a contender pauses before publishing its lease marker. Live ownership does not expire, and process exit releases the lock; legacy statusline handoff remains best-effort, so upgrade all running copies for the full guarantee.
- **Statusline watching no longer reacts to its own snapshot output.** Only bridge-file changes and rescan notices trigger ingestion; atomic replacements, including writes through a symlink to another file in the watched directory, remain live without a continuous disk-write and UI-update loop.
- **Failed statusline replacement keeps its restore backup when publication is uncertain.** A post-rename sync failure can no longer erase the displaced command; rollback happens only after rereading Claude settings confirms the original command is still installed.
- **Claude settings wiring now respects dotfile-managed configuration.** Existing JSON key order is preserved, symlinks remain symlinks, dangling links are rejected, and a link retarget cannot redirect a read-modify-write transaction to a different file.
- **Settings and tray updates no longer stall behind failed background work.** Watcher restarts remain interruptible, settings acknowledgments time out cleanly, tray repainting runs off the coordinator task, and transient operating-system paint failures are retried instead of cached as success.
- **Live usage state now stays ordered and supervised.** Older snapshot replies cannot overwrite newer events or refreshes, listener setup cannot leak across a closed popover, dropped refreshes are visible in logs, and an exhausted watcher generation remains supervised instead of silently leaving every source stopped.
- **Local usage caches stay bounded during normal use.** JSONL history is retained only for the current month plus the five-hour rollover tail, repeated file errors are rate-limited and reclaimed, statusline leases are swept safely, and Codex fallback discovery observes a prompt-path deadline.
- **Background polling no longer blocks async coordination or rewrites unchanged snapshots.** OpenAI key resolution runs off Tokio workers, presentation-only refreshes skip durable snapshot publication, and JSONL deduplication reuses cached results until files actually change.
- **Quota presentation now agrees across every shipped surface.** The tray, popover, compact CLI, TUI, and statusline share Anthropic source precedence, preserve model-specific weekly limits, tolerate small Codex duration drift, keep expired Codex values visibly stale, and use the same rounded severity and pace rules.
- **Partial OpenAI totals are visibly marked everywhere.** Compact and detailed CLI output, the TUI, statusline, and both popover layouts no longer present a truncated Costs response as a complete billed total.
- **OpenAI Costs requests now share one machine-wide gate.** `status`, `export`, the watcher, setup/doctor/Tauri validation, and statusline self-compose can no longer bypass one another and multiply requests. A granted attempt reserves its key and API-base identity for exactly 300 seconds on success, failure, cancellation, or crash, and performs no in-call retry.
- **OpenAI cache handoff is safe across old and new binaries.** The provider client migrates the prior statusline-only entry into a bounded 8-identity store, keeps a derived legacy headline projection for rolling upgrades, never persists keys or API base URLs, and serves stale headlines only to statusline while full-data callers defer.
- **Concurrent OpenAI refreshes no longer hold coordination across HTTP.** One short store-wide lease protects reservation and completion transactions, and token-checked completion prevents a late request from overwriting its successor.

### Security

- **rustls is updated for RUSTSEC-2026-0285**, which allowed TLS 1.3 handshake messages at the wrong encryption level.
- **The desktop webview runs under a restrictive Content Security Policy,** and the OpenAI admin-key link opens through an exact-URL allowlist rather than a general opener.

## [0.5.2] - Legibility - 2026-08-07

The docs site becomes the place to send someone. It hosts the user guide with real screenshots, plus install, CLI, and FAQ chapters, and the README stops being a second manual.

### Added

- **A docs site** (mdBook, deployed to GitHub Pages) hosting the rendered user guide, which now also explains why pace is a measured figure rather than a forecast (an earlier EWMA-based predictor was retired in favor of it).
- **Install, CLI Reference, and FAQ chapters.** The CLI reference documents every command, flag, exit code, and environment variable in one place. The FAQ answers questions in terms of what a user of a released build can actually do, rather than the code-level fixes the developer troubleshooting document carries.
- **Real screenshots in the documentation.** The published guide was showing nine `[capture: <state>]` placeholder lines; they are now images captured from the states gallery, with alt text and captions. Five sit in the guide and the four cell-state ones moved to the FAQ alongside the states they illustrate.

### Changed

- **The README is short-form and links to the site.** It keeps what is read on GitHub at the moment of download - the pitch, the install tables, the SmartScreen explainer, and the command list - and the site owns the long-form detail. About 70 lines lighter, and nothing it dropped is now homeless.
- **Developer troubleshooting is labeled as such.** `docs/TROUBLESHOOTING.md` reads like user documentation but prescribes code changes; it now says who it is for and points users at the FAQ.

### Fixed

- **Provider errors cannot expose reflected credentials.** Anthropic and OpenAI error bodies, malformed credential payloads, and JSON shape errors now redact complete secret-shaped values before applying the display-length bound, including a credential that crosses the truncation boundary.
- **The staged secret scan closes its binary and example-file gaps.** The pre-commit gate now inspects exact staged bytes for binary files, scans secret-bearing example content, blocks `.envrc` variants, and fails closed when staged content cannot be inspected.
- **An internal design record was being published.** mdBook copies every non-Markdown file under its source root verbatim, so a dated engineering review was live on the docs site. The book's source root is now scoped to `docs/src/`, which makes the rule one line: what is under `docs/src/` is public.
- **The published site carried characters the project prohibits.** mdBook's smart-punctuation default rewrote `...` into a Unicode ellipsis in the rendered HTML, which a source-level check cannot see. It is off, and CI now scans the generated output too.
- **A mistyped chapter would have published as an empty page.** mdBook's `create-missing` default silently creates a file for any `SUMMARY.md` entry that lacks one, so the build stayed green. It is off, and CI asserts every expected page exists and carries its heading.

## [0.5.1] - Reach - 2026-07-22

You can install the CLI without a Rust toolchain now, on all three operating systems. Linux gets its first install path that is not `cargo install`.

### Added

- **Prebuilt `balanze-cli` binaries on every release** for Windows (x64 and arm64), macOS (Apple Silicon), and Linux. The Linux build is statically linked against musl, so it runs on any distribution regardless of how old its glibc is. Each archive ships a sibling `.sha256`.
- **A Homebrew tap.** `brew install oszkar/balanze/balanze-cli` for the CLI on macOS and Linux, and `brew install --cask oszkar/balanze/balanze` for the desktop app. The tap updates itself whenever a release is published.

### Changed

- **A platform with no credential store is no longer treated as a broken one.** Linux wires no OS keychain, and that used to surface as a raw keyring error. Now `set-openai-key` explains there is nowhere to store the key and names `BALANZE_OPENAI_KEY` **before** asking you to paste one, `setup` skips the key step rather than prompting for something it cannot save, and `doctor` reports the missing store as a warning - or as OK when the environment variable is already supplying the key.
- **Intel Macs are documented as unsupported.** The release workflow has only ever built `aarch64-apple-darwin`, but the README offered "the macOS DMG" with no architecture, so an Intel user could download a build that cannot run. The README, the PRD support matrix, and the release notes now say Apple Silicon; `deny.toml` no longer vets the Intel dependency graph it never shipped.
- **Releases ship SHA-256 checksums** (`windows-x64-checksums.txt`, `macos-aarch64-checksums.txt`, plus a `.sha256` beside each CLI archive) so a download can be verified against what CI built. The raw `.app.tar.gz` bundle is deliberately not checksummed: its filename changes on upload, so the recorded hash could never be matched against the file you download. Take the DMG if you want a verifiable macOS download.
- Windows code signing is recorded as declined on the merits rather than "optional". Microsoft no longer grants SmartScreen reputation for EV certificates, so no certificate at any price buys a clean first run; the README now explains the SmartScreen prompt and points at the checksums and public source instead.

### Fixed

- **The macOS installer now enforces the documented macOS 15+ floor.** `tauri.conf.json` carried no `minimumSystemVersion`, so the DMG fell back to Tauri's 10.13 default and would install on macOS versions Balanze does not support, failing later instead of at install time.

## [0.5.0] - Distribution & Legibility - 2026-07-16

The first binary release: a signed and notarized macOS DMG/app plus an unsigned Windows MSI/NSIS on GitHub Releases, so someone can download and run Balanze without a Rust toolchain. Alongside it: launch-at-login, a README refresh with a popover screenshot and the download install path, and the Balanze mark replacing the last scaffold placeholders.

### Added
- **Launch at login** - a Settings toggle registers Balanze with the OS (the Windows `Run` key, a macOS LaunchAgent) so the tray app comes back after a reboot instead of waiting for a manual launch. The OS login item is the source of truth, so the toggle still reads correctly if you clear the item outside Balanze.

### Changed
- **Balanze branding replaces the scaffold placeholders** - the app icon (file manager, taskbar, installer, DMG, and the tray's boot icon) and the webview favicon were still the stock Tauri/Vite artwork; every platform size is now generated from the Balanze mark. The popover header also shows the mark beside the wordmark.
- **The popover opens in Details** - Details is now the default view and leads the display selector, and Compact becomes a true glance view (no provider-plan subtitles, no Subscription Leverage box). The two modes are now named **Compact** and **Details**.
- **macOS release builds are signed and notarized** - the release workflow imports an Apple Developer ID certificate and notarizes the app, so Gatekeeper does not warn on a downloaded build. Builds you compile yourself are still unsigned.

### Fixed
- **Popover legibility** - stronger metadata contrast, a minimum text size, 24px hit targets on the key controls, shared warning-surface tokens, and a semantic `main` landmark.
- **Codex quota keys off the worst window, not always the 5-hour one** - the tray, popover, and CLI could disagree on the same snapshot (a weekly window at 95% sitting as grey secondary text under a green 4% headline). Every surface now selects the highest-utilization window as the headline.
- **Codex cell goes stale when any window has reset, not just the headline** - a live-but-lower window could hide an already-expired one, undercounting usage.
- **Balanze no longer waits forever for Claude Code's first session** - if `~/.claude/projects` doesn't exist yet at launch (a fresh Claude Code install, or Balanze autostarting before Claude Code), the watcher now polls until it appears instead of exiting and leaving the Anthropic cells blank until the next restart.
- **Codex populates immediately at launch instead of after 60 seconds** - the safety poll's first-tick skip, meant to avoid double-reading the statusline, was also delaying Codex's only feeder.
- **OpenAI billed totals reject non-finite amounts** - a malformed `NaN` / `Infinity` amount string from the API could silently publish as `$0` or approximately `$9.2 trillion`; it's now a shape error instead.

## [0.4.4] - Hardening - 2026-07-15

A reliability and correctness pass across the surfaces before v0.5 Distribution: a Codex quota under-report fix, strictly read-only Claude credentials on every platform, supervised race-free settings transitions, a consistent weekly window everywhere, and a cleaner default statusline.

### Changed
- **Statusline glyph grammar** - every segment now renders as `<emoji> <content>` with the emoji naming the provider: `✳️` for Claude, `🌀` for Codex, `🧠` for context, `💰` for the session cost estimate.
- **OpenAI API spend is off the default statusline** - it is an uncapped dollar figure with no rolling window, so it never read well against a line that is otherwise percent-of-window. **If you already have a `settings.json`, this is migrated automatically on load** - a `statusline.lines` that still matches the old default template is rewritten to the new one; a customized `statusline.lines` is left untouched.
- **Local source ingestion follows file replacement** - Claude JSONL truncations, atomic rewrites, growing in-place rewrites (detected via bounded probes of the committed prefix), and deletions now replace or remove only that file's owned events before cross-file deduplication.
- **Claude credentials are read-only on every platform** - Expired or rejected credentials now consistently ask the user to run `claude login`.

### Fixed
- **Codex quota reads the account limit, not a single model's** - a Codex session that touched a per-model window (for example the Spark model) could make the parser report that model's near-empty window as the whole account's quota, silently under-reporting Codex usage.
- **Consistent weekly window across surfaces** - the weekly-window label (`7d`) and its reset countdown now render identically across the tray, popover, CLI, and statusline.
- **Live settings changes no longer drop or race** - provider toggles and key changes now go through one supervised, acknowledged transition.
- **Claude Code OAuth re-reads and retries on token rotation again** - the CLI regained its one-time credential re-read and retry after a 401, matching the watcher's behavior. Provider errors now persist to `snapshot.json` without triggering a redundant `usage_updated` event or extra tray work.
- **Statusline fallback cache hardened** - concurrent coding-agent prompts don't stall or duplicate the machine-wide 5-minute OpenAI refresh.

## [0.4.3] - Codex maturity - 2026-07-10

Codex gets first-class treatment: both rolling windows (5-hour and weekly) now surface across the tray, popover, cards, CLI, and statusline, alongside a parser-reliability fix, honest file logging, and a quieter macOS Keychain path.

### Added
- **Codex 5h + weekly windows everywhere** - all surfaces now show Codex's both 5h and weekly usage.
- **File logging + `BALANZE_LOG`** - both binaries now honor `BALANZE_LOG` (same syntax as `RUST_LOG`; an invalid value warns and falls back to `info` instead of silently reverting) and write a daily-rotating log kept 3 days under the data directory's `logs/`, so a windowless launch (a double-click on Windows) still leaves a trail.
- **User guide** - a first-run-to-statusline walkthrough (`docs/GUIDE.md`), plus a tightened README and PRD.

### Fixed
- **Popover shows real over-limit overage instead of "none"** - the same bug the compact CLI view already fixed in v0.4.1. All other views now detect the breach from `used >= limit` and show `$X/$Y over limit (real)`, and CLI can no longer diverge.
- **Parser no longer stalls on a bad JSONL line** - the reader now skips any bad lines if present, while keeps the good events and advances the cursor past the batch.
- **macOS Keychain no longer re-prompts every poll** - the watcher was re-reading Claude Code's credential on every 5-minute tick, re-triggering the macOS access prompt each time.
- **Atomic-write durability errors are honest** - Unix parent-directory fsync failures are returned after rename instead of being silently treated as a fully durable success.

## [0.4.2] - Statusline maturity - 2026-07-07

The Claude Code statusline becomes a cross-provider, installable command - it replaces an existing statusline with backup/restore consent and enforces OpenAI Admin Costs politeness via an on-disk cache.

### Added
- **Cross-provider statusline** - merges Claude Code subscription quota with OpenAI costs (real billed spend) and Codex CLI quota in a single prompt line.
- **`statusline_render` crate + style engine** - configurable display segments, ANSI color/threshold scaling, and dark/light palettes.
- **Self-compose fallback path** - a headless, no-app fallback that reads Codex files locally and fetches OpenAI costs directly behind a short 3s timeout.
- **OpenAI cost cache** - enforces the 5-minute OpenAI politeness gate machine-wide via a 300s TTL file cache, keyed securely by FNV-1a key fingerprints.
- **Replace and restore with consent** - setup replaces an existing statusline in Claude Code's `settings.json` with user consent, saving a backup to restore it cleanly at any time.
- **Generalized rate limits** - parses arbitrary rate-limit window arrays dynamically, preparing for future Anthropic rate-limit windows.
- **Sonnet 5 pricing** - vendored the Sonnet 5 price table into the list-price leverage estimate.

### Changed
- **Unified quota coloring** - one green / yellow / orange / red scale at 50 / 75 / 90 now spans the tray, popover, CLI, and statusline (the statusline previously stayed neutral until 70). Every surface classifies the rounded displayed value, so a shown percentage and its color always agree at a cutoff.

### Fixed
- **Safe settings modification** - stopped settings save paths from clobbering a malformed configuration, bailing with a hint instead of defaulting.
- **Stale statusline guard** - checked `captured_at` freshness and clock skew on statusline snapshots in the coordinator and UI, falling back to live OAuth if stale.
- **Pace freshness** - kept window pace metrics fresh across poller ticks, refresh requests, and settings transitions.
- **Windows Vite 8 deadlock** - forced the dev server to bind `127.0.0.1` instead of `localhost`, fixing a Node.js IPv6 module-runner hang on Windows.
- **UI synchronization** - fixed watcher-to-store update delivery and popover store synchronization during live refresh events.
- **Tray title and tooltip name the worst window** - the icon color, the macOS menu-bar title, and the hover tooltip now derive from one view, so a red icon can no longer sit beside a low number. The tooltip explains the color and shows connecting / unavailable states; the cryptic C / O labels are gone.

## [0.4.1] - CLI maturity - 2026-06-27

CLI maturity: `balanze-cli` becomes a first-class, scriptable surface. `status` is now colored, and `doctor` / `export` / `watch` (TUI) / `completions` land alongside an exit-code taxonomy.

### Added
- **clap-derive CLI surface** - the whole command tree moved to clap (new `cli` module); bare `balanze-cli` still defaults to `status`. New global flags `-v`/`--verbose`, `--quiet`, `--no-color`, `--strict`, `--version`, plus auto-generated `--help`/`-h`.
- **Colored `status`** - the compact 4-quadrant matrix is colored on a TTY, honoring `NO_COLOR` / `--no-color` / non-TTY; a shared `present` module replicates the tray's 50 / 90 color-bucket thresholds so the CLI and tray cannot diverge.
- **`doctor [--offline]`** - per-integration diagnostics; `--offline` skips the network validation of the OpenAI key. `setup`'s readiness summary reuses the same probes (one keychain read per run).
- **Exit-code taxonomy** - `0` ok / `1` other / `2` usage / `3` auth / `4` network / `5` degraded-under-`--strict`; `main` classifies the outcome once and `doctor` shares the taxonomy.
- **`export [-o <file>]`** - stateless CSV of usage history, re-derived from JSONL each run (nothing persisted): Claude `(day, model)` rows with token counts + a list-price *leverage* column (`jsonl_list_price`, estimate) and OpenAI current-month *billed* rows (`openai_admin_costs`, real) in provenance-separated columns that are never summed.
- **`watch` TUI** - on an interactive terminal `balanze-cli watch` draws a bounded ratatui/crossterm TUI (`q` / `Esc` / `Ctrl-C` to quit; `r` refreshes).
- **Shell completions + man page** - `completions <shell>` (bash, zsh, fish, powershell, elvish) and a hidden `man` subcommand print to stdout; a `build.rs` also renders both into `OUT_DIR` for packaging.

### Changed
- **Breaking: the CLI moved from bare flags to subcommands.** `balanze-cli --json` is now `balanze-cli status --json`; `balanze-cli --sections` is now `balanze-cli status --sections`; `balanze-cli --watch` is now `balanze-cli watch`. Bare `balanze-cli` (no subcommand) still defaults to `status`. `-v` is now a global flag (was status-local).
- **`--quiet` is scriptable** - it suppresses the human-readable status matrix (but NOT `--json`, which is data) and trims `doctor` to WARN/FAIL lines only.

### Fixed
- **Over-limit pay-as-you-go overage now reads as real billed money.** Past the monthly cap, Anthropic flips the `extra_usage` block to `is_enabled=false` while keeping the real billed amount (and clamps utilization to 100%). The compact matrix, `--sections`, and the `watch` TUI all keyed on `is_enabled` alone and mislabeled it "not configured" / "not available" / "not enabled" - hiding real spend exactly when it was highest. Now detected from `used >= limit` and shown as `$X/$Y over limit (real)`.
- **statusLine UTF-8 BOM tolerance** - `balanze-cli statusline` strips a leading UTF-8 BOM before parsing, so a BOM-prefixed payload (e.g. piped from PowerShell) no longer reads as a parse error.

## [0.4.0] - UI maturity - 2026-06-23

The popover stops reading like a scaffold. New type system and a design-token set, real empty / loading / error states across every cell, a first-run welcome, and parity between the 2 views.

### Added
- **Design-token foundation + machined tiles** - a self-hosted type system, design tokens for spacing / type scale / color, machined-depth tiles, and content-hugging popover height.
- **Real cell states across the matrix:**
  - **Actionable empty states** - not-detected, add-OpenAI, and retry prompts replace silently blank cells.
  - **`SourceUnavailable` coordinator state** - a not-configured source is now distinct from an errored one.
  - **Plain-language cold-start cell** - a connecting source reads in plain language, no jargon tooltip.
  - **Neutral tray gauge color for the no-data state** - no misleading color before there is data to show.
- **First-run welcome** - first launch auto-opens the popover and fires a notification so the tray icon is discoverable.
- **Cards view reaches parity with the Grid** - Anthropic state + burn indicator, the OpenAI column (connect / dismiss / error), quota-state gating, and aligned source badges / tooltips / labels.
- **OpenAI key validation on save** - the key is validated before it lands, with inline admin-key help and surfaced link-open failures.
- **Dev-only states gallery** - a standalone CSR harness rendering every popover screen for visual review and snapshotting.

### Changed
- **Provenance badges trimmed to the billed-money signal** - badges now mark only real billed spend, cutting noise from cells where provenance is unambiguous.

### Fixed
- **Accessibility, motion, and currency-format polish** - reduced-motion handling, focus / a11y on the column controls, and consistent currency formatting.

## [0.3.1] - Settings & trust - 2026-06-20

The Settings UI lands - keys, live provider toggles, statusLine wiring - alongside the trust pass: real keychain persistence on Windows, the macOS Keychain OAuth read, and honest Codex staleness.

### Added
- **Settings UI in the popover** (gear icon).
  - Manage OpenAI Admin key straight on the UI (Set / Replace / Remove)
  - Toggle each provider live - a disabled provider's cell clears instead of going stale
  - Wire/unwire Claude Code's `statusLine` on the UI, bringing the desktop app to parity with `balanze-cli setup`.
- **Degraded-state banner** - a stale or errored source shows a visible warning naming the affected sources instead of silently blanking the cell.

### Changed
- **Toolchain pinned to a single source** - Rust 1.94.0 via `rust-toolchain.toml`, Bun 1.3.13 via `packageManager`.
- **OpenAI money is `i64` micro-USD end to end**, with snapshot schema versioning and uniform serde-error redaction at the JSON-parse boundaries.
- **Watcher reads Claude JSONL incrementally** (per-file byte cursor) instead of full-reparsing on every change - no CPU spike during an active Claude session.
- **Vendored Claude price table** refreshed to LiteLLM `1ccc1e5` (2026-06-18); adds `claude-opus-4-8` and `claude-fable-5` so the subscription-leverage estimate prices current-default-model usage instead of dropping it into `skipped_models`.

### Fixed
- **Windows keychain persistence** - migrated to `keyring-core` plus the OS-native store crates, registered once at startup via `keychain::init_default_store`. Closes the v0.1 known issue.
- **macOS Anthropic quota** - recent Claude Code on macOS keeps its OAuth credential in the login Keychain. Balanze now reads it as a read-only source; an expired token surfaces "re-run `claude login`" rather than a refresh attempt (Claude Code keeps sole ownership of token rotation).
- **Codex quota honesty** - when the rollout's window has already reset, the cell degrades `✓` to a `⚠ stale` marker instead of a confidently-wrong used %; short windows now render human units (a 5-hour window reads `5h`, not `0d`). An absent `~/.codex/sessions` (Codex not installed) is treated as a quiet not-configured state, not a `codex_quota_error` on every tick.
- **Popover** - a single refresh control in the header, a 1px adaptive border so edges show over a same-colored background, ESC to dismiss. It re-pulls the snapshot via `get_snapshot` on every open, so it self-heals if the `usage_updated` listener is ever orphaned.
- **Watcher reliability** - pollers build the HTTP client per tick and retry instead of freezing a cell on a one-time build failure; dead watcher tasks self-heal and a coordinator panic exits the Tauri host cleanly; request timeouts are bounded.
- **Statusline drift tolerance** - a partial/incomplete `rate_limits` window degrades to `None` instead of erroring the whole payload; an out-of-range `resets_at` window is dropped with a warning instead of being rewritten to the Unix epoch.

## [0.3.0] - UI: the popover PoC - 2026-06-10

The Tauri surface - the hero artifact. Gauge tray + glanceable popover, wired live to the v0.2 watcher spine.

### Added
- **Tauri popover + gauge tray icon.** Color-shifting ring gauge (RGBA rendered at runtime, repaint deduped by `(ColorBucket, title_text)`); hidden-on-launch, left-click toggles, blur hides.
- **Popover views.** Transposed matrix grid (providers as columns, quota/billed rows, pace tick inline on the usage bar) + a Cards density view; "Subscription leverage" box; burn number; source/confidence on hover; light/dark.
- **Live IPC**: commands `get_snapshot`, `refresh_now`; events `usage_updated`, `degraded_state`.
- **`TauriSink` filled** - real tray paint + emit (was the compile-only seam-check skeleton in v0.2). `tauri-plugin-single-instance` prevents double-launch.

## [0.2.0] - Liveness - 2026-06-03

The data updates itself. New live spine = statusline-push + JSONL `notify`; OAuth demoted to a backoff'd fallback poll.

### Added
- **`balanze-cli --watch`** - long-running refresh loop; `StdoutSink` (TTY redraw) + `JsonlSink` (one JSON doc/line); supervised under `tokio::select!`.
- **`watcher` crate** - the only `notify` importer; spawns `jsonl` / `statusline` / `openai_poll` / `safety` (+ `oauth_poll` when enabled), feeding the coordinator.
- **Claude Code statusLine integration** - `claude_statusline` crate + `balanze-cli statusline` (live 5h/7d quota + session cost, zero-auth); `setup` offers to wire it. Atomic `statusline.snapshot.json` is the IPC bridge the watcher reads.
- **Real pay-as-you-go overage surfaced** - `extra_usage` spent/limit/% (cents; reconciled against claude.ai).
- **Tagged-DTO `--json`** - every money cell is `{ value_micro_usd, source, confidence, details }`.
- **HTTP-date `Retry-After`** (IMF-fixdate + delta-seconds; past dates clamp to 0).
- **Criterion baselines** for the cost/parse hot paths (`compute_cost` / `summarize_window` / `incremental_parser`; local-only).

### Changed
- **Pace view replaces the EWMA predictor** (`Snapshot.pace`, `window::pace`); `predictor` crate retired. R1: the list-price estimate leaves the matrix cell → separate "Subscription leverage" line.
- `Settings::oauth_poll_interval_secs` (default 300; floor-clamped to 300 per §3.1).
- Anthropic API-$ estimate hard-labeled "subscription leverage, NOT billed".
- `set-openai-key` uses a masked TTY prompt / piped stdin (no longer positional argv).
- `--json` redacts `org_uuid` / Codex `session_id` unless `-v`.
- `release.yml` requires an explicit `v*.*.*` tag input.

### Fixed
- JSONL discovery unions every project root - dual-install machines no longer undercount.
- `--watch` anchors the JSONL window to the OAuth reset (CLI ≡ watcher) via a shared `summarize_jsonl` helper.
- Parse `extra_usage` when `utilization` is `null` at $0 usage (#56).

## [0.1.1] - 2026-05-19

OAuth keepalive + the v0.2 de-risk foundations (Tracks A + B), shipped in one tag.

### Added
- **Proactive Anthropic OAuth refresh** - `refresh_access_token` + atomic anti-clobber `write_back`; pre-flight refresh + one 401-retry. Bearer no longer hard-fails every ~7-8 h.
- Cap window anchored to OAuth's `resets_at` (was `now − 5h`), removing clock-drift error.
- **`snapshot_composer` crate** - one `compose()` shared by the CLI and the future watcher (parity-tested).
- **`backoff` crate** - exponential policy + async retry, wired into both HTTP clients (CLI fail-fast; watcher standard).

### Changed
- `anthropic_oauth` is now also a *writer* of `~/.claude/.credentials.json` (atomic, perms-preserving, OAuth fields only).

## [0.1.0] - 2026-05-15

v0.1 - **"Data"**: a complete, honest four-quadrant data layer as a CLI. Distribution is source-only (`cargo install --git ... balanze_cli`).

### Added
- **`balanze-cli`** - `status` (4-quadrant compact view) / `setup` / `set-openai-key` / `clear-openai-key` / `settings`; `status` takes `--sections` / `--json` / `-v`.
- **Four-quadrant matrix** - Anthropic quota % (OAuth) · Anthropic API $ estimate (JSONL × LiteLLM, labeled leverage) · OpenAI Codex quota % · OpenAI API $ real billed (Admin Costs).
- Crates: `claude_parser` (JSONL parse/dedup/incremental), `claude_cost` (pure estimate vs vendored prices), `anthropic_oauth`, `openai_client`, `codex_local`, `window`, `state_coordinator` (actor scaffold), `settings` (atomic), `keychain`.
- `balanze-cli setup` interactive auth wizard; a 4-test end-to-end integration suite; CI on Windows + macOS; Dependabot.
- README, AGENTS.md, SECURITY.md, MIT LICENSE.

### Changed
- Conventional Commits enforced by a blocking `commit-msg` hook.
- CLI binary is **`balanze-cli`** (`balanze` reserved for the tray app).
- `default-members = ["crates/*"]` - bare `cargo` skips `src-tauri`, so the CLI builds with no GUI stack.

### Known issues
- **Windows keychain backend silently no-ops** (`keyring 3.6.3`). Workaround: `BALANZE_OPENAI_KEY`. Real fix rides the settings UI (`keyring`→`keyring-core` v4, v0.3.1).
- Anthropic API $ is an *estimate*, not real spend (official Usage & Cost API is org-admin-gated - Phase-0 NO-GO).


[Unreleased]: https://github.com/Oszkar/balanze/compare/v0.6.0...HEAD
[0.6.0]: https://github.com/Oszkar/balanze/compare/v0.5.4...v0.6.0
[0.5.4]: https://github.com/Oszkar/balanze/compare/v0.5.3...v0.5.4
[0.5.3]: https://github.com/Oszkar/balanze/compare/v0.5.2...v0.5.3
[0.5.2]: https://github.com/Oszkar/balanze/compare/v0.5.1...v0.5.2
[0.5.1]: https://github.com/Oszkar/balanze/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/Oszkar/balanze/compare/v0.4.4...v0.5.0
[0.4.4]: https://github.com/Oszkar/balanze/compare/v0.4.3...v0.4.4
[0.4.3]: https://github.com/Oszkar/balanze/compare/v0.4.2...v0.4.3
[0.4.2]: https://github.com/Oszkar/balanze/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/Oszkar/balanze/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/Oszkar/balanze/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/Oszkar/balanze/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/Oszkar/balanze/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Oszkar/balanze/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/Oszkar/balanze/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/Oszkar/balanze/releases/tag/v0.1.0
