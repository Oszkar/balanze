# Balanze user guide

## First run

1. [Install the desktop app, CLI, or both](install.md). Open the app or run `balanze-cli` to see which sources are available.
2. If you already use Claude Code or Codex, Balanze reads their local files. Claude quota can also come from your existing Claude Code sign-in.
3. Optionally [connect OpenAI billing](#connecting-openai) or [enable the Claude Code statusline](#the-claude-code-statusline). Neither is required for Codex quota.

On the desktop app, first launch auto-opens the popover and fires a notification so the tray icon is easy to find.

![Settings panel with tray preferences, usage sources, and a saved OpenAI key](assets/guide/settings-configured.png)

*Settings in a build from `main` with an OpenAI key configured.*

## Reading the popover

The popover groups quota and billed charges by provider. The Claude Code list-price estimate appears separately.

![Details view with stacked Anthropic and OpenAI cards showing quota bars and billed spend](assets/guide/details-two-providers.png)

*The default Details view, with a card for each provider.*

<a id="the-matrix"></a>

### Quotas and charges

- **Claude quota** uses fresh Claude Code statusline data first, then Anthropic OAuth. Each available window shows its own reset time.
- **Claude extra usage** shows the overage Anthropic reports if you enabled pay-as-you-go extra usage. Otherwise the cell reads **not available**.
- **Codex quota** comes from local session files. Depending on your plan, you may see a 5-hour window, a weekly window, or both. Both layouts show a positive credits balance when reported. Credits reflect the latest available session data.
- **OpenAI API spend** shows month-to-date charges for the organization associated with the Admin key.

![Anthropic billed cell showing a real dollar overage amount badged as real](assets/guide/overage-billed.png)

*The Anthropic billed cell showing a real overage amount.*

### Subscription leverage (a separate estimate)

Balanze applies bundled API prices to this month's Claude Code activity. The result estimates what the same usage would cost at list prices. **Details** shows how many events were priced when model names or prices are missing.

### Pace and burn

- **Pace** compares quota used with time elapsed. A value above 1.0x means you're using quota faster than time is passing.
- **Burn** is the recent token rate for the active Claude session.

### Source and confidence

Cells carry a badge for real billed money so you can tell it apart from an estimate at a glance. Hover any cell for its source and confidence.

### Details vs Compact

Choose **Details** for per-provider cards and individual Claude windows. **Compact** shows a smaller grid with a summary of each provider.

![Compact grid with one row per provider and one column per metric](assets/guide/compact-grid.png)

*The Compact grid.*

## Tray indicators

Choose how the tray shows usage under **Settings > Tray appearance**. Versions before 0.6.0 have one indicator without these options.

- **Tray icons** defaults to **One per provider**. Select **One combined icon** to show the higher of the two selected percentages. Disabling Codex hides its separate icon.
- **Quota window** defaults to **Highest utilization**. Choose 5-hour or weekly to track that window for both providers. If a provider lacks the selected window, its quota appears unavailable.
- **macOS** shows Cla/Cdx. Turn on **Show percentages in the menu bar** to add exact values. **Windows** shows A/O with percentages in the tooltips. You can pin each icon from the hidden-icons area.

Hover to see which window drives the fill. The bar turns yellow at 50%, orange at 75%, and red at 90%. Stale data keeps its last fill with a violet marker. Either icon opens the same popover and offers **Open**, **Save Diagnostics...**, and **Quit**.

![Windows taskbar with separate A and O tray indicators](assets/guide/windows-tray.png)

*Windows indicators at the tested display scale.*

## Connecting OpenAI

OpenAI API spend needs an OpenAI **Admin** key (`sk-admin-...`), created in your OpenAI org's API-key settings. A regular `sk-...` key will not reach the Admin Costs API.

Codex quota comes from local Codex session files and does not need an Admin key.

Provide the billing key any of these ways:

- On Windows and macOS, `balanze-cli setup` or `balanze-cli set-openai-key` (masked prompt).
- The popover's settings panel (Set / Replace / Remove). The key is validated before it is saved, and stored in your OS keychain - never written to disk in plaintext.
- The `BALANZE_OPENAI_KEY` env var (handy for CI or a locked keychain; takes precedence over the keychain).

Without a billing key, the spend cell offers a connect prompt. Codex quota remains available when local Codex data exists.

![OpenAI cells replaced by an add-OpenAI call to action](assets/guide/openai-connect-cta.png)

*The "add OpenAI" affordance before a key is set.*

## The Claude Code statusline

Install [the CLI](install.md#command-line-tool) and make sure Claude Code can find `balanze-cli` on its `PATH`. Enable the statusline in desktop Settings or run `balanze-cli setup`, then restart Claude Code.

![Default statusline with model, context usage, estimated session cost, Claude pace and reset timers, and Codex quota](assets/claude-statusline.png)

The default layout shows the model above your context usage, estimated session cost, and available quota windows. The Claude countdowns show time until reset. [OpenAI billing is optional](cli.md#statusline).

If another tool already controls the statusline, Balanze asks before replacing its command and saves a backup. Use **Restore** in Settings or run `balanze-cli statusline restore` before removing the CLI.

## States you might see

Balanze names each situation instead of blanking a cell - cold start, "not detected", a stale window, a fetch error. Each one is described with a screenshot in the [FAQ](faq.md#states-you-might-see).

## The CLI in brief

`balanze-cli` prints a compact summary. Run `balanze-cli watch` in a terminal for a live view.

![Live terminal view showing quota bars, charges, pace, and estimated Claude Code usage value](assets/cli-watch.png)

When piped, `watch` writes text summaries. Use `balanze-cli watch --json` for one JSON object per update. For a CSV of Claude history and available current-month OpenAI charges, run `balanze-cli export -o usage.csv`.

See the [CLI reference](cli.md) for commands, exit codes, and the JSON schema.

## Settings

The popover's gear opens settings:

- **OpenAI Admin API key** - expand to add, replace, or remove the OpenAI Admin key.
- **Provider toggles** - control Anthropic OAuth, Codex reads, and OpenAI billing independently. Disabling Anthropic OAuth leaves local Claude JSONL and statusline reads available.
- **Claude Code status line** - expand to enable, turn off, or restore the Claude Code statusline.
- **Launch at login** - start the desktop app when you sign in.

## Linux

Linux supports the [CLI](install.md#command-line-tool). For OpenAI billing, supply `BALANZE_OPENAI_KEY` through your environment. Linux has no Balanze keychain integration. Local usage and Codex quota work without this key.

## Troubleshooting

If something looks wrong, `balanze-cli doctor` diagnoses each integration with a hint per source. Common questions and their answers are in the [FAQ](faq.md).
