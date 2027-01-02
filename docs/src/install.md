# Install

**Desktop app (tray popover):** download from [GitHub Releases](https://github.com/Oszkar/balanze/releases/latest) - no Rust toolchain required.

| Your machine | Download | First run |
|---|---|---|
| macOS 15+, Apple Silicon | `Balanze_<version>_aarch64.dmg`, or `brew install --cask oszkar/balanze/balanze` | Signed and notarized - Gatekeeper should not warn. |
| Windows 11, x64 | `Balanze_<version>_x64_en-US.msi` | Unsigned. SmartScreen may show a warning. |

The Windows MSI and NSIS (`_x64-setup.exe`) installers provide the same app. On macOS, the DMG and Homebrew cask both install the signed, notarized desktop app.

The desktop app supports Apple Silicon Macs and x64 Windows PCs. Windows Arm64 users can install the [standalone CLI](#command-line-tool).

**Windows installers are unsigned.** If SmartScreen warns that the publisher is unknown, [verify the installer](#verifying-a-download) before deciding whether to proceed. If the hash differs, discard the file.

## Verifying a download

Download `windows-x64-checksums.txt` or `macos-aarch64-checksums.txt` from the same release as the installer. For a CLI archive, download the matching `.sha256` file and hash the archive before extracting it. The raw macOS app bundle has no published checksum.

Replace `<version>` with the release you downloaded, matching the filename exactly, and compare the output against the corresponding line in the checksums file:

```powershell
# Windows (PowerShell)
Get-FileHash .\Balanze_<version>_x64_en-US.msi -Algorithm SHA256
```

```bash
# macOS
shasum -a 256 Balanze_<version>_aarch64.dmg
```

## Command-line tool

Install the CLI separately for terminal use or the Claude Code statusline. The desktop installers do not include it.

| Platform | Install |
|---|---|
| macOS (Apple Silicon) | `brew install oszkar/balanze/balanze-cli` |
| Linux (x64) | `brew install oszkar/balanze/balanze-cli`, or download `balanze-cli-*-x86_64-unknown-linux-musl.tar.gz` |
| Windows (x64) | Download `balanze-cli-*-x86_64-pc-windows-msvc.zip` |
| Windows (arm64) | Download `balanze-cli-*-aarch64-pc-windows-msvc.zip` |

Direct downloads: extract the archive and put `balanze-cli` somewhere on your PATH. Every archive ships a sibling `.sha256` so you can verify it against what CI built.

The Linux binary is statically linked against musl. For OpenAI billing on Linux, supply `BALANZE_OPENAI_KEY` through your environment. Balanze has no Linux keychain integration.

The macOS CLI archive is unsigned. Homebrew is the recommended installation method. If Gatekeeper blocks a direct download, verify the archive before opening it.

### Building the CLI from source

Install Rust 1.100.1 or newer. On Linux, also install a C compiler for the TLS dependency.

```bash
cargo install --locked --git https://github.com/Oszkar/balanze balanze_cli
balanze-cli --version
```

The CLI build skips the desktop GUI libraries. For desktop builds, see [Develop](https://github.com/Oszkar/balanze#develop).

For a full walkthrough - first run, reading the popover, connecting OpenAI, wiring the statusline - see the [User Guide](GUIDE.md).

## Updating

Read the [release notes](https://github.com/Oszkar/balanze/releases/latest) for compatibility changes, especially if you consume CLI JSON or CSV. Quit the desktop app and stop any `balanze-cli watch` sessions. Update every copy you use so they share the same settings and OpenAI request limits.

| Installed with | How to update |
| --- | --- |
| Homebrew | Run `brew upgrade --cask oszkar/balanze/balanze` for the app or `brew upgrade oszkar/balanze/balanze-cli` for the CLI. |
| Windows installer | [Verify](#verifying-a-download) and run the new installer. Use the same installer type as before (MSI or EXE). |
| macOS DMG | Verify the DMG, open it, and replace Balanze in Applications. |
| CLI archive | Verify and extract the archive, then replace the executable on your `PATH`. |
| Cargo | Repeat the [source install command](#building-the-cli-from-source). |

Restart the app and check `balanze-cli --version` if you use the CLI.

## Uninstalling

The app and CLI share settings and credentials. If you're keeping one, keep the data and keys it needs.

1. **Before removing the CLI**, run `balanze-cli statusline restore` if you enabled the Claude Code statusline. This restores the previous command or removes Balanze's entry. Restart Claude Code to apply the change.
2. **Before removing the desktop app**, turn off **Launch at login** in Settings.
3. **For a complete uninstall**, remove any saved OpenAI key in Settings or run `balanze-cli clear-openai-key`. If you set `BALANZE_OPENAI_KEY` for Balanze, remove it from the environment and wherever you configured it. Removing a local copy leaves the key valid at OpenAI.
4. Quit Balanze, stop any `watch` sessions, and remove each component using its original installation method.

| Installed with | How to remove |
| --- | --- |
| Homebrew | Run `brew uninstall --cask oszkar/balanze/balanze` for the app or `brew uninstall oszkar/balanze/balanze-cli` for the CLI. |
| Windows installer | Open **Settings > Apps > Installed apps**, find Balanze, and choose **Uninstall**. |
| macOS DMG | Move Balanze from Applications to the Trash. |
| CLI archive | Remove the `balanze-cli` or `balanze-cli.exe` executable you placed on your `PATH`. |
| Cargo | Run `cargo uninstall balanze_cli`. |

### Optional local data cleanup

Once all copies have stopped, you can remove the following Balanze folders to discard settings, snapshots, logs, and cached billing data. Restore the statusline first because its backup lives in Balanze settings.

| Platform | Settings and data | Cache |
| --- | --- | --- |
| Windows | `%APPDATA%\oszkar\Balanze\config` and `%APPDATA%\oszkar\Balanze\data` | `%LOCALAPPDATA%\oszkar\Balanze\cache` |
| macOS | `~/Library/Application Support/me.oszkar.Balanze` | `~/Library/Caches/me.oszkar.Balanze` |
| Linux | `~/.config/balanze` and `~/.local/share/balanze` | `~/.cache/balanze` |

These are the defaults. Linux respects `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, and `XDG_CACHE_HOME`. Leave Claude Code and Codex files and credentials in place. Any CSV exports or diagnostic bundles you saved separately remain where you saved them.
