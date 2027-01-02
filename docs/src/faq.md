# FAQ & Troubleshooting

Start with `balanze-cli doctor`. It checks each integration and prints a hint per source, which answers most of what follows.

If you are looking for the developer-facing traps (Tauri dependency pinning, the dev-server hang, parser internals), those live in [`docs/TROUBLESHOOTING.md`](https://github.com/Oszkar/balanze/blob/main/docs/TROUBLESHOOTING.md) in the repository.

## States you might see

Balanze names each situation instead of blanking a cell.

- **Cold start** - a source is still connecting.
  ![Quota cells showing loading skeletons](assets/guide/state-cold-start.png)
- **Claude Code not detected** - a neutral "not configured" state, not an error. The tray stays neutral and raises no warning.
  ![Anthropic cells reading not detected in neutral styling, with no warning color](assets/guide/state-not-detected.png)
- **Stale window** - a window that already reset retains its last known value with a `stale` marker.
  ![Codex cell with a stale marker](assets/guide/state-stale-window.png)
- **Fetch error** - a failed source shows an error placeholder and raises the degraded-state banner naming the affected source.
  ![OpenAI cell showing an error placeholder above the degraded-state banner](assets/guide/state-fetch-error.png)

## The tray icon is missing, duplicated, or flickering

With [separate tray indicators](GUIDE.md#tray-indicators), the default, two icons are expected when both providers are visible. Select **Settings > Tray appearance > One combined icon** for a single indicator. Versions before 0.6.0 have one indicator.

For an unexpectedly missing or duplicated indicator, first check the Windows hidden-icons area or whether the macOS menu bar is crowded. If the icon is still missing, duplicated, or repeatedly flickering, please [file an issue](https://github.com/Oszkar/balanze/issues/new) with your OS version and the desktop app version. The separately installed CLI can have a different version.

## The statusline is wired but my Claude Code prompt is blank (Windows)

Check that Claude Code can find `balanze-cli`. Install the [standalone CLI](install.md#command-line-tool), run `balanze-cli --version` in the shell you use to start Claude Code, then restart Claude Code after any `PATH` changes.

If you configured the command manually in `~/.claude/settings.json`, use forward slashes in Windows paths. Backslashes can be interpreted as escapes in JSON and Git Bash. With the CLI on `PATH`, the entry looks like this inside the existing settings object.

```json
{
  "statusLine": {
    "type": "command",
    "command": "balanze-cli statusline"
  }
}
```

## Codex segments appear in my statusline even though the app is not running

That is expected, not a bug. When no fresh snapshot exists, `balanze-cli statusline` composes those segments itself: Codex comes from local files, and (only when your configured line actually contains `{openai_cost}`, which the default template does not) OpenAI cost uses the same 300-second gate as the desktop app and every CLI command. A recent result can be reused, and a failed or in-flight attempt prevents another request until its reservation expires. Statusline may show the last headline with a stale marker during that window.

Starting the desktop app or `balanze-cli watch` produces a fresh snapshot, which takes precedence.

## Balanze is using a lot of CPU while Claude Code is active

Normal appends are read incrementally; replaced or rewritten files need rereading. If high CPU persists, please [file an issue](https://github.com/Oszkar/balanze/issues/new) noting roughly how large `~/.claude/projects` is.

## Codex shows only a weekly window

The available windows depend on your Codex plan. ChatGPT Pro 100 (`prolite`), for example, supplies only a weekly account-wide window. Balanze shows both 5-hour and weekly windows when Codex supplies both, and never invents an absent window. The compact CLI status shows only the highest-utilization window; `status --sections`, `watch`, the popover, and statusline show both when available.

## Does the Windows app combine usage from WSL?

Not currently. Host and WSL environments can have separate local activity files even when signed into the same accounts. WSL-only activity can leave host readings stale, and concurrent usage can leave activity totals incomplete. [Shared-account host/WSL support](https://github.com/Oszkar/balanze/issues/297) is being investigated; account-wide quota percentages must not be added together.

## My OpenAI key is rejected

OpenAI API billing needs an **Admin** key (`sk-admin-...`), created in your organization's API-key settings. A regular `sk-...` key cannot reach the Admin Costs API and will be refused. `balanze-cli doctor` distinguishes the two. Validation shares the same 300-second gate as normal fetching, so it can report a deferred result after any recent attempt instead of bypassing the cooldown. OpenAI organization selection is not supported; Balanze uses the organization associated with the key.

At UTC month rollover, an attempt started just before the new month can keep validation and full OpenAI data for the same API key and normalized API base deferred for up to 5 minutes. This is the deliberate machine-wide request guarantee, not evidence that the current key is invalid. Retry after the reservation expires.

## Claude data stopped updating

Balanze reads Claude Code's OAuth credential strictly read-only and never refreshes it. When it expires, re-run:

```bash
claude login
```

Balanze picks the refreshed credential up on its next poll. It never writes, mirrors, or backs up that credential.

**On macOS this can take up to 30 minutes.** Recent Claude Code stores its credential in the login Keychain rather than a file, and once Balanze has seen an expired or rejected one it waits half an hour before reading the Keychain again, so it is not prompting you for access every poll. Restart Balanze after `claude login` if you would rather not wait.

## How do I share logs for a bug report?

Right-click the tray icon and choose **Save Diagnostics...**. Balanze writes a folder named `Balanze-diagnostics-<date>-<time>` to your Downloads folder (your home folder if there is no Downloads) and opens it. Nothing is uploaded; attach the folder's files to an issue yourself.

The folder contains the most recent Balanze log files (up to three per app), the latest usage snapshot, and a `README.txt` listing what was included. API keys, OAuth tokens, and Bearer tokens are replaced with `...REDACTED` before writing. It never includes your Balanze settings, credentials, Claude or Codex session files, or the OpenAI cost cache. Usage figures and file paths (which may contain your OS user name) are included, so look it over before sharing.

## macOS keeps asking for Keychain permission

Local builds can prompt again after recompilation because their signature may change. For the desktop app, use the [signed and notarized DMG](install.md). The standalone CLI is distributed separately.

Still stuck, or found something that looks like a bug rather than an answer here? [File an issue](https://github.com/Oszkar/balanze/issues/new).
