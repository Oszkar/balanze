# CLI Reference

Run `balanze-cli` with no arguments for `status`. The CLI works independently of the desktop app.

Every command accepts the [global flags](#global-flags). Run `balanze-cli help`, or `--help` on any subcommand, for the same reference at the terminal.

## `status`

Shows Claude and Codex quota, Claude extra usage, and OpenAI organization charges. OpenAI Costs is shared with every other Balanze process through an exact 300-second gate; a recent failed or in-flight attempt can therefore defer that source instead of starting another request.

Status works without a running desktop app or watch process. It reads Claude's local statusline snapshot and prefers its quota when fresh (up to 15 minutes old and not future-dated), falling back to OAuth. Both compact and `--sections` output identify the selected quota source. OAuth is still fetched when enabled because it supplies billed extra usage; a usable quota fallback does not hide an OAuth failure. An absent Claude projects directory and missing OAuth credentials are neutral, and missing statusline files simply allow fallback. Actual statusline read/freshness failures are included in `--strict` classification.

Status honors provider settings before I/O: the Anthropic toggle controls OAuth, the Codex toggle controls local Codex reads, and the OpenAI toggle controls billing unless a non-empty `BALANZE_OPENAI_KEY` overrides it. Local Claude JSONL and statusline reads remain enabled. JSONL parsing preserves valid complete records around malformed lines and invalid UTF-8; an unfinished trailing record is deferred until a later invocation. Skipped corrupt records are logged as warnings.

| Flag | Effect |
|---|---|
| `--json` | Machine-readable JSON instead of the formatted view. Wins over `--sections` if both are given. |
| `--sections` | A per-source detailed view: cadence bars, model breakdown, the Codex rolling window. |

On a terminal it renders like this:

```text
=== Balanze status (2026-05-20 04:27:42 UTC) ===

                    Quota %                                 API $ (real billed)
Anthropic           ok 82% 5h, 88% 7d (oauth)               $20.92/$25.00 overage (real)
OpenAI              ok 6% 7d (codex go)                     $4.20 (admin costs)

Pace: 5h 82% used / 60% elapsed (1.4×);  7d 88% used / 95% elapsed (0.9×)
Subscription leverage: ~$2197.11 of this month's Claude Code usage at API list prices (leverage - NOT billed)
```

Without pay-as-you-go "Extra usage" enabled on claude.ai, the Anthropic API-$ cell reads `- not available` instead, and only the leverage line carries a Claude dollar figure. That is deliberate: Anthropic exposes no per-user API spend, and the cell is never backfilled with a substitute number.

### The `--json` schema

`status --json` (and `watch --json`) currently emit schema version 3. Version 3 adds the nullable `codex_quota.credits` object (`has_credits`, `unlimited`, and `balance` as whole credits, null when the provider reports none). Version 2 added the nullable `claude_oauth_unavailable: string | null` field so a consumer can distinguish "Claude Code not installed" from a cold start. All version 1 fields keep their existing names and types, but consumers that reject unknown schema versions must explicitly accept versions 2 and 3 before upgrading.

The `anthropic_api_cost`, `claude_oauth.extra_usage`, and `openai` objects include `value_micro_usd` (integer millionths of a US dollar), `source`, `confidence`, and `details`. Use `confidence` to distinguish estimates from billed amounts. See the [JSON contract](https://github.com/Oszkar/balanze/blob/main/docs/ARCHITECTURE.md#ipc-contract).

## `watch`

In a terminal, `watch` opens a live view. Press `r` to redraw the current snapshot. Press `q` or `Esc` to quit. When piped, it writes compact text summaries separated by `---`. Use `--json` for machine-readable output.

Watch honors `--quiet` by suppressing the human display and shutdown message; explicit `--json` still streams data. `--no-color` and non-empty `NO_COLOR` disable TUI colors. Source failures do not stop watch: on Ctrl-C or `q`, its final snapshot uses the same exit classification as status (auth 3, network 4, other degraded state 5 only with `--strict`). Recovered errors do not affect the final exit code; fatal task failures exit 1. Any expired Codex window makes the rollout stale for display and strict classification. Cached values carry inline stale markers when their source fails.

| Flag | Effect |
|---|---|
| `--json` | Stream one JSON document per line instead of the live view. Implies non-interactive output even on a TTY. |

## `doctor`

Diagnoses each integration one at a time - Claude OAuth credential, Codex rollout files, the OpenAI keychain entry or environment variable - and prints an actionable hint next to anything that is not OK. This is the first thing to run when a cell looks wrong.

| Flag | Effect |
|---|---|
| `--offline` | Skip the network check on the OpenAI key. This is a **presence** check only: any non-empty value passes, so a truncated or malformed key still reports OK. Drop `--offline` to have the key actually tried against the API. |

## `export`

Builds a CSV from all available local Claude history and current-month OpenAI charges. Claude rows group token counts and list-price estimates by UTC day and model. OpenAI rows group billed charges by line item. Export runs independently of the status provider toggles. With a configured key, it can reuse a cached Costs result or request one subject to the shared five-minute limit.

| Flag | Effect |
|---|---|
| `-o`, `--output <OUTPUT>` | Write to a file instead of stdout. |

### Columns

| Column | Claude row | OpenAI row |
|---|---|---|
| `section` | `claude` | `openai` |
| `provenance` | `jsonl_list_price` | `openai_admin_costs` |
| `period_start` / `period_end` | the same single UTC day | the current-month window |
| `model_or_line_item` | the model | the billed line item |
| `event_count`, `tokens_*` | per day and model | empty |
| `leverage_list_price_usd` | list-price estimate, never money billed; empty means the model is unpriced, distinct from a priced `0.000000` | empty |
| `billed_usd` | empty | real billed spend |
| `partial` | empty - the JSONL walk reads full history | `true` when OpenAI returned a paginated Costs response and this month is understated, otherwise `false` |

A `partial` of `true` also prints a warning on stderr, and makes `export --strict` exit 5. Without `--strict` the export still succeeds with exit 0: the CSV carries the fact in the column, so a redirected export stays self-describing.

### Export exit codes

Export follows the [CLI exit codes](#exit-codes). A rejected OpenAI key exits **3** and an unreachable provider exits **4**. A Claude JSONL read failure is local I/O and exits **1**, even when its message mentions something connection-shaped.

## `completions`

Prints a shell completion script to stdout for the named shell. See [Shell completions](#shell-completions) below for how to install the output.

| Argument | Values |
|---|---|
| `<SHELL>` | `bash`, `zsh`, `fish`, `powershell`, `elvish` |

## `setup`

The interactive setup wizard. Walks through storing the OpenAI Admin key and offers to wire the Claude Code statusline, backing up any command it replaces first. This is the recommended first command to run after installing the CLI.

## `set-openai-key`

Prompts for an OpenAI Admin key (masked input) and stores it in the OS keychain. On Linux, where no OS credential store is wired, this command cannot save anything and tells you so - use the `BALANZE_OPENAI_KEY` environment variable instead.

## `clear-openai-key`

Removes the saved OpenAI key from the keychain and disables OpenAI billing in settings. To rotate a key on Windows or macOS, clear it and then `set-openai-key` with the replacement.

If you use `BALANZE_OPENAI_KEY`, change or unset it separately. It takes precedence over the keychain and is the only supported key source on Linux.

## `settings`

Prints the loaded settings as JSON on stdout, including defaults for missing fields. The settings file path goes to stderr.

## `statusline`

Claude Code supplies session data on stdin and displays the rendered output. [Enable the statusline](GUIDE.md#the-claude-code-statusline) through `setup` or desktop Settings. The default layout includes the model, context usage, estimated session cost, and available Claude and Codex windows.

The optional `{openai_cost}` segment adds organization charges. It is off by default. When enabled, the statusline can reuse a recent snapshot or request costs through the shared five-minute limit. A stale marker identifies an older total during a deferred refresh.

### `statusline restore`

Restores the previous command or removes Balanze's entry if there was no backup. If another command has since taken over, Balanze leaves it in place.

## `man`

Prints the man page in roff format to stdout. Hidden from `--help` because it exists for packagers rather than for interactive use, but documented here so it is a decision rather than a secret.

```bash
balanze-cli man > balanze-cli.1
```

## Global flags

These apply to every subcommand, including the bare default (`balanze-cli` with no subcommand, which runs `status`).

| Flag | Effect |
|---|---|
| `-v`, `--verbose` | Surface account-identifying fields (org uuid, Codex `session_id`) that are omitted by default. |
| `--quiet` | Suppress non-essential output. |
| `--no-color` | Disable ANSI color. `NO_COLOR` is also honored - see [Environment variables](#environment-variables). |
| `--strict` | Treat a degraded source as failure: a stale or errored source that would otherwise exit 0 exits 5 instead. See [Exit codes](#exit-codes). |
| `-h`, `--help` | Print help for the command. At the top level, `-h` gives a short summary and `--help` the long form; on every subcommand, both just print help. |

`-V` / `--version` prints the CLI version, but it is **top-level only**: `balanze-cli --version` works, `balanze-cli status --version` does not.

## Exit codes

Use the exit code to distinguish authentication, network, and local errors.

| Code | Meaning |
|------|---------|
| 0 | OK (a degraded source still exits 0 unless `--strict`) |
| 1 | unexpected / other error |
| 2 | usage error (bad flags / unknown subcommand; clap owns this) |
| 3 | Authentication failed, or `doctor` found no usable data source. |
| 4 | network: a provider was unreachable |
| 5 | degraded: a source was stale or errored (only with `--strict`) |

An unconfigured provider is neutral for `status`, even with `--strict`. For `doctor`, a missing credential can produce a warning, which becomes exit **5** with `--strict` if there are no failures. If **no data source is usable**, `doctor` adds an authentication failure and can exit **3** even without `--strict`.

## Environment variables

| Variable | Effect |
|---|---|
| `BALANZE_OPENAI_KEY` | An OpenAI Admin key. Takes precedence over the OS keychain on every platform, which makes it the escape hatch when a keychain is locked, and the only supported route on Linux. |
| `CODEX_CONFIG_DIR` | Codex configuration root. Balanze looks for the `sessions` subdirectory inside it. |
| `BALANZE_LOG` | Log verbosity, same syntax as `RUST_LOG` (for example `BALANZE_LOG=debug`). Applies to both the CLI and the desktop app. An invalid value warns and falls back to `info`. |
| `NO_COLOR` | Honored alongside `--no-color`. |

Logs go to stderr and to a daily-rotating file kept for three days, under the OS-conventional data directory's `logs/` folder.

## Shell completions

`balanze-cli completions <shell>` prints a script to stdout (bash, zsh, fish, powershell, elvish):

```bash
balanze-cli completions bash > ~/.local/share/bash-completion/completions/balanze-cli
balanze-cli completions zsh  > "${fpath[1]}/_balanze-cli"
balanze-cli completions fish > ~/.config/fish/completions/balanze-cli.fish
```

For a walkthrough of what these commands look like in practice, see the [User Guide](GUIDE.md). If something still looks wrong, the [FAQ](faq.md) covers the questions that come up most.
