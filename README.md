<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/src/assets/logo-white.svg">
    <img src="docs/src/assets/logo.svg" alt="Balanze" width="140">
  </picture>
</p>

<h1 align="center">Balanze</h1>

<p align="center">
  <a href="https://github.com/Oszkar/balanze/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/Oszkar/balanze/ci.yml?branch=main&label=ci&logo=github"></a>
  <a href="https://github.com/Oszkar/balanze/releases"><img alt="Version" src="https://img.shields.io/github/v/release/Oszkar/balanze?display_name=tag&label=version&color=blue"></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue"></a>
  <a href="Cargo.toml"><img alt="Rust" src="https://img.shields.io/badge/rust-1.100.1%2B-orange?logo=rust&logoColor=white"></a>
  <a href="https://oszkar.github.io/balanze/"><img alt="Docs" src="https://img.shields.io/badge/docs-mdbook-blue"></a>
</p>

<p align="center">
  Track Claude and Codex quotas, see when they reset, and check OpenAI API spend from your system tray, terminal, or Claude Code statusline.
</p>

<p align="center">
  <a href="https://github.com/Oszkar/balanze/releases/latest">Download</a> ·
  <a href="https://oszkar.github.io/balanze/GUIDE.html">User guide</a> ·
  <a href="https://oszkar.github.io/balanze/cli.html">CLI reference</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/src/assets/popover-dark.png">
    <img src="docs/src/assets/popover-light.png" alt="Balanze popover showing Claude and Codex quota bars, billed charges, and a separate Claude Code cost estimate" width="360">
  </picture>
</p>

Balanze is a local-first tool for personal use. It reads your existing Claude Code and Codex sessions and can query your providers directly. You can use either provider on its own. **You don't need an OpenAI Admin key to track Codex quota.**

## Install

Choose the desktop app, the standalone CLI, or both. The [latest release](https://github.com/Oszkar/balanze/releases/latest) includes prebuilt downloads for these platforms.

| Platform | Desktop app | CLI archive |
| --- | --- | --- |
| macOS 15+ (Apple Silicon) | Signed and notarized `.dmg` | `balanze-cli-*-aarch64-apple-darwin.tar.gz` |
| Windows 11 (x64) | `.msi` or `-setup.exe` | `balanze-cli-*-x86_64-pc-windows-msvc.zip` |
| Windows (Arm64) | Unavailable | `balanze-cli-*-aarch64-pc-windows-msvc.zip` |
| Linux (x64) | Unavailable | `balanze-cli-*-x86_64-unknown-linux-musl.tar.gz` |

**Windows installers are unsigned.** SmartScreen may warn when you open one. [Verify the SHA-256 checksum](https://oszkar.github.io/balanze/install.html#verifying-a-download) against `windows-x64-checksums.txt` before proceeding. The macOS DMG checksum is in `macos-aarch64-checksums.txt`. Each CLI archive has its own `.sha256` file.

For a manual CLI install, extract the archive and put `balanze-cli` (`balanze-cli.exe` on Windows) on your `PATH`. With Homebrew, use the command for the component you want.

```sh
# Desktop app on Apple Silicon
brew install --cask oszkar/balanze/balanze

# CLI on Apple Silicon or x64 Linux
brew install oszkar/balanze/balanze-cli
```

## First run

- **Desktop** - Launch Balanze and click its tray or menu bar icon to open the popover. Open **Settings** to choose usage sources.
- **Terminal** - Run `balanze-cli` for a one-time summary or `balanze-cli watch` for a live view. Run `balanze-cli doctor` if a source is missing.

**Tray icons on `main`** - Source builds show separate Claude and Codex indicators by default. In **Settings > Tray appearance**, choose the window with the highest percentage used (the default), the 5-hour window, or a weekly window. A combined icon shows the higher of the two selected percentages. [Version 0.5.4](https://github.com/Oszkar/balanze/releases/tag/v0.5.4) has a single indicator.

### Claude Code statusline

Install the CLI on Claude Code's `PATH`, then enable the statusline in desktop settings or run `balanze-cli setup`.

![Claude Code statusline showing Opus, 42% context usage, a $2.50 session estimate, Claude quota and reset countdowns, and Codex quota](docs/src/assets/claude-statusline.png)

The default layout shows the model on the first line. In this example, the session has used 42% of its context window and has an estimated API cost of $2.50. The arrows show how quickly you're using Claude quota relative to the time elapsed. Codex limits appear at the end.

If you replace an existing statusline command, Balanze backs it up. Run `balanze-cli statusline restore` to bring it back or remove Balanze's statusline if there was no previous command.

## What the numbers mean

| Metric | Source and scope |
| --- | --- |
| Claude quota | Claude Code's statusline takes priority when fresh. Balanze also checks Anthropic using your Claude Code sign-in. You can see 5-hour, weekly, and model-specific limits when available. |
| Claude extra usage | Anthropic's reported subscription overage when extra usage is enabled. This excludes general Anthropic API spending. |
| Codex quota | Local Codex session files in `~/.codex/sessions/` supply rate limits and remaining credits when reported. |
| OpenAI API spend | The OpenAI Costs API reports month-to-date charges for the **organization** associated with your Admin key. Run `balanze-cli status --sections` for line items. |

The pace marker compares the share of quota used with the share of the window that has elapsed. Balanze marks retained Claude quota as stale and hides pace when neither source is fresh. Data older than 15 minutes, dated in the future, past a reset, or affected by a source error counts as stale.

**Subscription leverage** estimates what this month's local Claude Code usage would cost at API list prices. Balanze applies bundled LiteLLM prices to token counts from local logs and keeps the estimate separate from billed charges. The **Details** view flags partial estimates when some events lack a model name or price.

### Credentials and network access

Balanze reads Claude Code's OAuth credentials without modifying or refreshing them. If they expire, run `claude login`. You can turn off Anthropic OAuth in Settings and keep local Claude usage and statusline data.

For OpenAI billing, add an **Admin key** in Settings or run `balanze-cli setup`. Windows and macOS store the key in the OS keychain. On Linux, supply it through `BALANZE_OPENAI_KEY`. This environment variable takes precedence over the keychain on every platform. Balanze limits Costs requests for the same key and endpoint to one every five minutes across cooperating processes on the machine.

See the [user guide](https://oszkar.github.io/balanze/GUIDE.html) for setup screenshots and the [FAQ](https://oszkar.github.io/balanze/faq.html) for troubleshooting.

## Using the CLI

Run `balanze-cli watch` to follow both providers in a live terminal view.

![Balanze watch showing 5-hour and weekly quota bars for Claude and Codex, billed charges, Claude usage pace, and estimated list-price value](docs/src/assets/cli-watch.png)

In this example, Claude has used 38% of the 5-hour quota with 61% of the window elapsed. Press `r` to redraw the current snapshot or `q` to quit.

```sh
balanze-cli                         # Compact summary, equivalent to status
balanze-cli status --sections       # Detailed windows, models, and charges
balanze-cli status --json           # One JSON document
balanze-cli watch                   # Interactive in a terminal, text when piped
balanze-cli watch --json            # One JSON object per update, one per line
balanze-cli doctor --offline        # Skip OpenAI key validation over the network
balanze-cli export -o usage.csv     # Export usage and costs
```

**Scripting** - Both JSON commands emit schema version 3. Check `schema_version` before consuming the output. Use `--strict` to get a nonzero exit code for degraded sources. See the [CLI reference](https://oszkar.github.io/balanze/cli.html) for fields, [exit codes](https://oszkar.github.io/balanze/cli.html#exit-codes), key management, and shell completions.

**CSV export** - Each run reads all available local Claude history, grouped by UTC day and model. With a configured key, it also includes available current-month OpenAI charges by line item. Check the `partial` column for incomplete OpenAI totals. Export reads these sources independently of the status view's provider toggles. Estimated and billed dollars have separate columns.

## Updating and uninstalling

**Update** the desktop app and CLI separately. Quit Balanze and stop any `watch` sessions first. With Homebrew, run `brew upgrade --cask oszkar/balanze/balanze` for the app and `brew upgrade oszkar/balanze/balanze-cli` for the CLI. For direct downloads, [verify the new files](https://oszkar.github.io/balanze/install.html#verifying-a-download), then run the new installer or replace the app or CLI binary.

**Before removing the CLI**, run `balanze-cli statusline restore` if you enabled the Claude Code statusline. If you're removing Balanze completely, turn off **Launch at login** and remove any saved OpenAI key in Settings or with `balanze-cli clear-openai-key`. Unset `BALANZE_OPENAI_KEY` separately if you configured it for Balanze.

See the [uninstall guide](https://oszkar.github.io/balanze/install.html#uninstalling) for platform-specific steps and optional local data cleanup.

## Develop

From the repository root, use rustup to pick up the [pinned Rust toolchain](rust-toolchain.toml). The CLI builds without the desktop libraries. On Linux, install a C compiler for the TLS dependency.

```sh
cargo run --locked -p balanze_cli -- status
cargo test --locked -p balanze_cli
```

### Desktop and frontend

The desktop app uses Tauri 2 and Svelte 5. Install Bun 1.3.13 (pinned in [package.json](package.json)) and Node.js for the install script. Windows builds need Visual Studio Build Tools with C++ support and the WebView2 runtime. macOS builds need Xcode Command Line Tools.

```sh
bun install
bun run tauri dev
```

For frontend work without a running desktop app, `bun run gallery` opens the component gallery on port 1430 with simulated data and writes disabled. Run `bun run check` for type checking and `bun run test` for Vitest.

### Workspace checks

Bare `cargo build` and `cargo test` skip `src-tauri`. Full workspace checks include it and require the platform GUI libraries. On Debian or Ubuntu, install them with `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev build-essential libssl-dev libglib2.0-dev pkg-config`.

With `just`, `cargo-nextest`, and `cargo-deny` installed, use the [workspace recipes](justfile). Run `just check` for formatting, Clippy, frontend checks, and dependency policy, then run `just test` for Rust and frontend tests. Windows recipes use PowerShell 7+.

In a Git checkout, `bun install` installs [Lefthook hooks](lefthook.yml). They scan staged changes for secrets, check formatting and frontend types where applicable, enforce Conventional Commits, and run workspace Clippy and nextest before a push.

## Contributing

Balanze is a personal project. [Open an issue](https://github.com/Oszkar/balanze/issues) to report a bug or discuss a change before sending a pull request. **Report vulnerabilities privately** using the [security policy](docs/SECURITY.md#reporting-a-vulnerability).

Start with the [architecture and crate map](docs/ARCHITECTURE.md) and [contribution rules and validation matrix](AGENTS.md). See the [product roadmap](docs/PRD.md) for scope and [developer troubleshooting](docs/TROUBLESHOOTING.md) for build and runtime issues.

## Acknowledgments

Thanks to the [LiteLLM](https://github.com/BerriAI/litellm) maintainers for the model pricing data behind [Claude Code estimates](crates/claude_cost/README.md#provenance). [Tauri](https://tauri.app/) and [Svelte](https://svelte.dev/) power the desktop app, and [Ratatui](https://ratatui.rs/) powers the live terminal view.

## License

[MIT](LICENSE). Balanze is independent of Anthropic and OpenAI and is neither endorsed nor sponsored by them.
