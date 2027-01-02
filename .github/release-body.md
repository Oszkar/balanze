Balanze v0.6.0 - Glanceable tray & menu bar

See Claude and Codex usage without opening the popover. This release adds a tray indicator for each provider, a choice of quota window, and a redacted diagnostics folder. It also updates Claude pricing and makes settings changes safer. See the [full changelog](https://github.com/Oszkar/balanze/blob/v0.6.0/CHANGELOG.md) for details.

**What's included**

- Separate Claude and Codex utilization bars, or one combined icon. macOS can show percentages in the menu bar; Windows shows them in tooltips.
- A tray quota window preference: highest utilization (default), 5-hour, or weekly.
- **Save Diagnostics...** in the tray menu creates a local folder of redacted logs and the current snapshot. Nothing is uploaded.
- Opus 5.6, Sonnet 5.6, Fable 5.2, and Mythos 5.2 are priced in the leverage estimate.
- A simpler settings panel, plus safer handling of Claude status line changes, newer or symlinked settings files, and damaged local records.

**Before upgrading**

- Two tray icons now appear by default when Codex is enabled. For a single icon, choose **Settings > Tray appearance > One combined icon**. On Windows, each icon may need to be pinned from the hidden-icons area.
- Upgrade every running copy, including the desktop app and any `balanze-cli` on your PATH. An older copy that saves settings resets the new tray preferences, and the machine-wide OpenAI request and settings-write guarantees require upgraded processes.
- CLI JSON output stays at **schema version 3**, and the CSV export columns are unchanged from v0.5.4. If you are upgrading from an older release, check the changelog for earlier schema changes.

**Desktop app**

- **Windows (x64):** `Balanze_*_x64_en-US.msi`, or `Balanze_*_x64-setup.exe` for the NSIS installer. Unsigned - SmartScreen will warn on first run; click "More info" -> "Run anyway". [Why we don't sign](https://github.com/Oszkar/balanze/blob/main/docs/PRD.md#code-signing).
- **macOS 15+ (Apple Silicon):** `brew install --cask oszkar/balanze/balanze`, or download `Balanze_*_aarch64.dmg`. Signed and notarized - Gatekeeper should not warn. Intel Macs are not supported.

**Command-line tool**

- **Homebrew (macOS and Linux):** `brew install oszkar/balanze/balanze-cli`.
- **Direct download:** `balanze-cli-*-x86_64-pc-windows-msvc.zip`, `balanze-cli-*-aarch64-pc-windows-msvc.zip`, `balanze-cli-*-aarch64-apple-darwin.tar.gz`, or `balanze-cli-*-x86_64-unknown-linux-musl.tar.gz` (static, runs on any Linux). Extract and put `balanze-cli` on your PATH.
- The macOS CLI archive is unsigned. A browser download is quarantined by Gatekeeper; either install via Homebrew, which is not, or run `xattr -d com.apple.quarantine balanze-cli` once.

**Verify a download** against the `*-checksums.txt` files (installers) or an archive's sibling `.sha256` (CLI). The raw `*.app.tar.gz` bundle is not checksummed - take the DMG if you want a verifiable macOS download.
