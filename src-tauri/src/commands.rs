//! Tauri command surface (IPC contract, AGENTS.md §4 #9).
//!
//! Read/refresh: `get_snapshot` + `refresh_now` reach the coordinator via the
//! managed `StateCoordinatorHandle` (async - they await the coordinator).
//!
//! Settings, keychain, and statusline commands are async commands whose
//! synchronous work runs through `spawn_blocking`, so filesystem, subprocess,
//! and keychain latency never stalls a tokio worker. Secret hygiene (§3.4): the API key
//! is never logged or echoed, and `get_settings` returns only the non-secret
//! `Settings` shape - the key itself never crosses back to the frontend.
//!
//! statusLine: `get_statusline_status` / `set_statusline_wired` /
//! `replace_statusline` / `restore_statusline` are async commands that delegate
//! to `claude_statusline` (the only owner/writer of the `statusLine` stanza in
//! Claude Code's `settings.json`, boundary #12). `set_statusline_wired` enforces
//! a no-clobber policy - it never overwrites or strips another tool's
//! `statusLine`. `replace_statusline` is the explicit, consent-driven override:
//! it backs the foreign command up to `settings.statusline.replaced_command`
//! before wiring (rolling back on failure); `restore_statusline` writes that
//! backup back (or unwires only Balanze's own line), then clears it.
//!
//! All commands return `Result<_, String>` derived from `anyhow`/error
//! `to_string()`.

use claude_statusline::{
    RestoreOutcome, STATUSLINE_INVOCATION, WireStatus, read_wire_status,
    replace_statusline_with_backup, restore_statusline_from_backup, settings_path_or_default,
    unwire_statusline, wire_statusline,
};
use settings::{Settings, SettingsPatch};
use state_coordinator::{Snapshot, StateCoordinatorHandle, StateMsg};
use tauri::State;
use tauri_plugin_autostart::ManagerExt;

async fn run_blocking<T, F>(operation: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|error| format!("blocking worker failed: {error}"))?
}

#[tauri::command]
pub async fn get_snapshot(handle: State<'_, StateCoordinatorHandle>) -> Result<Snapshot, String> {
    handle.query().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn refresh_now(handle: State<'_, StateCoordinatorHandle>) -> Result<(), String> {
    // NOTE: this re-emits the *current* snapshot (the coordinator re-notifies
    // the sink on `Refresh`), so the popover repaints with the latest known
    // state and catches up any missed live event. It does NOT trigger an
    // immediate provider re-poll or JSONL reparse - pollers run on their own
    // cadence. A true on-demand re-fetch (a refresh channel into the watcher
    // tasks) is a deferred "refresh_now mechanism" open sub-decision (a
    // refresh channel into the watcher tasks), not yet built.
    handle
        .send(StateMsg::Refresh)
        .await
        .map_err(|e| e.to_string())
}

/// Hide the popover window (ESC-to-dismiss). Window manipulation lives in Rust
/// (like the blur-hide, tray, and positioning), so the frontend asks via IPC
/// rather than holding a `core:window:allow-hide` capability - the webview gets
/// no window-mutation permission, only this one narrow action.
#[tauri::command]
pub fn hide_window(window: tauri::Window) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

/// Min/max popover window heights (logical px). The popover hugs content within
/// these bounds, so a one-provider view is shorter than a two-provider one.
pub const POPOVER_MIN_H: u32 = 220;
pub const POPOVER_MAX_H: u32 = 720;

/// Pure clamp so the bounds are unit-testable without a window.
pub fn clamp_popover_height(requested: u32) -> u32 {
    requested.clamp(POPOVER_MIN_H, POPOVER_MAX_H)
}

fn resized_outer_height(logical_height: u32, scale_factor: f64) -> u32 {
    (logical_height as f64 * scale_factor).round().max(1.0) as u32
}

/// Resize the popover to hug its content height, then re-anchor it to the
/// tray/dock. Window manipulation lives in Rust (like `hide_window`), so the
/// webview holds no direct size or position setter. The width is preserved
/// (only the height follows content); the new height is clamped to the
/// [`POPOVER_MIN_H`, `POPOVER_MAX_H`] bounds before it is applied.
#[tauri::command]
pub fn resize_popover(window: tauri::WebviewWindow, height: u32) -> Result<(), String> {
    let h = clamp_popover_height(height);
    let size = window.inner_size().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    // Capture the OLD outer height before resizing: `reanchor_after_resize`
    // needs it to pin the pre-resize bottom edge on Windows/Linux (set_size
    // leaves the top-left fixed, so the bottom would otherwise drift down).
    let old_outer = window.outer_size().map_err(|e| e.to_string())?;
    let new_outer = tauri::PhysicalSize::new(old_outer.width, resized_outer_height(h, scale));
    window
        .set_size(tauri::LogicalSize::new(
            (size.width as f64 / scale).round(),
            h as f64,
        ))
        .map_err(|e| e.to_string())?;
    crate::reanchor_after_resize(&window, old_outer.height, new_outer)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Whether Balanze is registered to launch at login. Reads the OS login-item
/// state directly via the autostart plugin, so the settings toggle stays
/// correct even if the user cleared the item through the OS - Balanze keeps no
/// duplicate flag (approach A: the OS is the source of truth, no `Settings`
/// field). The registry (Windows) / LaunchAgent (macOS) read runs on the
/// blocking pool like the other I/O commands (AGENTS.md §2.1).
#[tauri::command]
pub async fn get_launch_at_login(app: tauri::AppHandle) -> Result<bool, String> {
    run_blocking(move || app.autolaunch().is_enabled().map_err(|e| e.to_string())).await
}

/// Enable or disable launch-at-login. `enable` / `disable` write the Windows
/// `Run` key or the macOS LaunchAgent, so the work goes through `spawn_blocking`.
#[tauri::command]
pub async fn set_launch_at_login(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    run_blocking(move || {
        let manager = app.autolaunch();
        if enabled {
            manager.enable()
        } else {
            manager.disable()
        }
        .map_err(|e| e.to_string())
    })
    .await
}

/// Return the non-secret settings (`settings.json` shape). Never includes any
/// API key - secrets live in the OS keychain, not here (AGENTS.md §3.4).
#[tauri::command]
pub async fn get_settings() -> Result<Settings, String> {
    run_blocking(|| settings::load().map_err(|e| e.to_string())).await
}

/// Apply field-level non-secret settings intent and live-apply the exact
/// committed value: provider toggles and the poll cadence take effect without an app restart (see
/// [`apply_settings_live`]). The watcher's pollers clamp the cadence to the
/// §3.1 floor regardless of what lands here, so a too-small value is safe.
#[tauri::command]
pub async fn set_settings(
    patch: SettingsPatch,
    reload: State<'_, WatcherReload>,
) -> Result<Settings, String> {
    commit_settings_live(&reload, false, move || {
        let mut transaction = settings::begin_update().map_err(|e| e.to_string())?;
        patch.apply(transaction.settings_mut());
        transaction.commit_for_live().map_err(|e| e.to_string())
    })
    .await
}

/// Store a user-supplied API key in the OS keychain and mark its provider
/// configured. Only OpenAI keys are user-supplied - Anthropic uses Claude
/// Code's OAuth credential, which Balanze reads but never sets here.
///
/// Secret hygiene (§3.4): the key is validated, trimmed, written to the
/// keychain, and immediately dropped. It is never logged, echoed, or returned.
#[tauri::command]
pub async fn set_api_key(
    provider: String,
    key: String,
    reload: State<'_, WatcherReload>,
) -> Result<(), String> {
    let key = prepare_api_key(&provider, &key)?.to_string();
    // Saving a key implies the user wants this provider polled. Flip the
    // enable flag so the watcher picks it up, then live-apply. The settings lock
    // spans the keychain write and publication so another Balanze key operation
    // cannot interleave their ordering. On macOS the keychain call can display a
    // blocking ACL prompt while the lock is held. That tradeoff is intentional:
    // contenders time out explicitly instead of reordering the keychain and
    // provider-flag effects.
    commit_settings_live(&reload, true, move || {
        let mut transaction = settings::begin_update().map_err(|e| e.to_string())?;
        keychain::set(keychain::keys::OPENAI_API_KEY, &key).map_err(|e| e.to_string())?;
        transaction.settings_mut().providers.openai_enabled = true;
        transaction.commit_for_live().map_err(|e| {
            format!(
                "OpenAI key was saved to the keychain, but enabling the provider failed ({e}); retry after fixing settings.json"
            )
        })
    })
    .await
    .map(|_| ())
}

/// Outcome of probing a user-supplied API key against the provider WITHOUT
/// storing it, so the settings UI can give immediate feedback instead of the
/// user waiting up to a full poll interval to learn a key is wrong.
/// `ok` = the key authenticated. `retryable` = the check failed transiently
/// (network / rate limit), so the UI may offer "save anyway"; a non-retryable
/// failure means the key is definitively wrong and should not be stored.
#[derive(serde::Serialize)]
pub struct ApiKeyValidation {
    pub ok: bool,
    pub retryable: bool,
    pub message: Option<String>,
}

/// Probe a user-supplied API key against the provider without storing it. Async
/// (unlike the other key commands): it makes one fail-fast network request, the
/// same month-to-date costs call the poller uses, so a key that validates here
/// works for the real poll. Secret hygiene (§3.4): the key is never logged,
/// echoed, or persisted by this command.
#[tauri::command]
pub async fn validate_api_key(provider: String, key: String) -> Result<ApiKeyValidation, String> {
    let key = prepare_api_key(&provider, &key)?.to_string();
    Ok(match watcher::validate_openai_key(&key).await {
        watcher::KeyProbe::Valid => ApiKeyValidation {
            ok: true,
            retryable: false,
            message: None,
        },
        watcher::KeyProbe::Rejected(msg) => ApiKeyValidation {
            ok: false,
            retryable: false,
            message: Some(msg),
        },
        watcher::KeyProbe::Unreachable(msg) => ApiKeyValidation {
            ok: false,
            retryable: true,
            message: Some(msg),
        },
    })
}

/// Whether a user-supplied API key for `provider` exists in the OS keychain.
/// Lets the settings UI show a "key configured" affordance without ever reading
/// the key value. (Does not consider the `BALANZE_OPENAI_KEY` env override - the
/// UI affordance manages the keychain-stored key.)
#[tauri::command]
pub async fn has_api_key(provider: String) -> Result<bool, String> {
    if provider != "openai" {
        return Err(format!("unsupported provider: {provider}"));
    }
    run_blocking(|| keychain::exists(keychain::keys::OPENAI_API_KEY).map_err(|e| e.to_string()))
        .await
}

/// Remove a user-supplied API key from the keychain and disable its provider,
/// then live-apply (the cell clears). Idempotent - succeeds if no key existed.
#[tauri::command]
pub async fn clear_api_key(
    provider: String,
    reload: State<'_, WatcherReload>,
) -> Result<(), String> {
    if provider != "openai" {
        return Err(format!("unsupported provider: {provider}"));
    }
    commit_settings_live(&reload, true, || {
        // See set_api_key: a macOS prompt may hold the settings lock, but
        // releasing it here would let keychain and provider-flag order diverge.
        let mut transaction = settings::begin_update().map_err(|e| e.to_string())?;
        keychain::delete(keychain::keys::OPENAI_API_KEY).map_err(|e| e.to_string())?;
        transaction.settings_mut().providers.openai_enabled = false;
        transaction.commit_for_live().map_err(|e| {
            format!(
                "OpenAI key was removed from the keychain, but disabling the provider failed ({e}); retry after fixing settings.json"
            )
        })
    })
    .await
    .map(|_| ())
}

/// Requests acknowledged settings application, replacing watchers only when
/// needed. Managed in Tauri state by `boot_backend`.
pub struct SettingsTransition {
    pub settings: Settings,
    /// Key writes must restart even when the enabled flag stays unchanged.
    pub restart_watchers: bool,
    pub applied: tokio::sync::oneshot::Sender<Result<(), String>>,
}

impl SettingsTransition {
    pub fn requires_restart(&self, current: &Settings) -> bool {
        self.restart_watchers
            || self.settings.providers != current.providers
            || self.settings.oauth_poll_interval_secs != current.oauth_poll_interval_secs
    }
}

pub struct WatcherReload {
    tx: tokio::sync::mpsc::Sender<SettingsTransition>,
    /// Serializes persist-then-live-apply across concurrent settings commands.
    /// See [`commit_settings_live`] for why the ordering cannot be left to the
    /// settings file lock alone.
    sequencer: tokio::sync::Mutex<()>,
}

impl WatcherReload {
    pub fn new(tx: tokio::sync::mpsc::Sender<SettingsTransition>) -> Self {
        Self {
            tx,
            sequencer: tokio::sync::Mutex::new(()),
        }
    }
}

const SETTINGS_TRANSITION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// How long a settings command waits for the command ahead of it. Covers the
/// longest LEGITIMATE holder: the `settings` crate's own 5-second lock wait
/// plus [`SETTINGS_TRANSITION_TIMEOUT`]. Past that the holder is stuck on
/// something unbounded - on macOS, a keychain ACL prompt nobody has answered -
/// and the contender must say so instead of hanging. This preserves the
/// bounded wait contenders had before the sequencer existed, when they queued
/// on the settings file lock and surfaced its timeout.
const SETTINGS_SEQUENCER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Persist a settings mutation and live-apply the exact committed value as ONE
/// serialized unit, returning the committed settings.
///
/// The settings file lock orders the writes to `settings.json`, but it is
/// released the moment a commit lands - so with two concurrent commands the
/// live-apply sends can still reach the supervisor in the opposite order, and
/// the supervisor accepts whichever arrives last as the newest generation.
/// Live settings would then be older than disk settings (a provider the user
/// just disabled gets re-enabled by the stale transition) and generation gating
/// cannot catch it, because the stale value genuinely carries the newer
/// generation. Holding this mutex across both halves makes the two orders the
/// same order by construction.
///
/// The await it spans is the critical section itself, not unrelated work
/// (AGENTS.md §2.1). Every wait inside it is bounded - the sequencer by
/// [`SETTINGS_SEQUENCER_TIMEOUT`] and the live-apply half by
/// [`SETTINGS_TRANSITION_TIMEOUT`] - so a command that is stuck holding the
/// sequencer fails its contenders explicitly rather than hanging them.
async fn commit_settings_live<F>(
    reload: &WatcherReload,
    restart_watchers: bool,
    persist: F,
) -> Result<Settings, String>
where
    F: FnOnce() -> Result<(Settings, Option<std::io::Error>), String> + Send + 'static,
{
    commit_settings_live_with_timeouts(
        reload,
        restart_watchers,
        persist,
        SETTINGS_SEQUENCER_TIMEOUT,
        SETTINGS_TRANSITION_TIMEOUT,
    )
    .await
}

async fn commit_settings_live_with_timeouts<F>(
    reload: &WatcherReload,
    restart_watchers: bool,
    persist: F,
    sequencer_timeout: std::time::Duration,
    transition_timeout: std::time::Duration,
) -> Result<Settings, String>
where
    F: FnOnce() -> Result<(Settings, Option<std::io::Error>), String> + Send + 'static,
{
    // Give up BEFORE the persist step: a contender that timed out here has
    // written nothing, so the disk order it would have joined is unaffected.
    let _ordered = tokio::time::timeout(sequencer_timeout, reload.sequencer.lock())
        .await
        .map_err(|_| {
            "another settings change is still in progress (on macOS, an unanswered keychain prompt can hold one open); try again"
                .to_string()
        })?;
    let (settings, sync_error) = run_blocking(persist).await?;
    let live = apply_settings_live_with_timeout(
        reload,
        settings.clone(),
        restart_watchers,
        transition_timeout,
    )
    .await;
    if let Some(error) = sync_error {
        tracing::warn!(%error, "settings published but parent sync failed");
        return Err(match live {
            Ok(()) => "Settings applied, but crash durability could not be confirmed.".into(),
            Err(reason) => format!("{reason} Crash durability could not be confirmed."),
        });
    }
    live?;
    Ok(settings)
}

/// Await one supervised settings transition. Presentation-only changes keep
/// the current tasks and generation; polling or credential changes join and
/// replace them. Both paths await coordinator application before replying. A
/// closed supervisor is an explicit error, never a silently dropped update.
async fn apply_settings_live_with_timeout(
    reload: &WatcherReload,
    settings: Settings,
    restart_watchers: bool,
    timeout: std::time::Duration,
) -> Result<(), String> {
    let (applied, completed) = tokio::sync::oneshot::channel();
    tokio::time::timeout(timeout, async {
        reload
            .tx
            .send(SettingsTransition {
                settings,
                restart_watchers,
                applied,
            })
            .await
            .map_err(|_| "watcher settings supervisor has shut down".to_string())?;
        completed
            .await
            .map_err(|_| "watcher settings supervisor dropped the transition".to_string())?
    })
    .await
    .map_err(|_| {
        "Settings saved, but live application is unconfirmed because the transition timed out."
            .to_string()
    })?
}

/// Validate + normalize an inbound API key before it touches the keychain.
/// Returns the trimmed key on success. Pure (no I/O) so the validation
/// invariants are unit-testable; never logs or echoes the key.
fn prepare_api_key<'a>(provider: &str, key: &'a str) -> Result<&'a str, String> {
    if provider != "openai" {
        return Err(format!("unsupported provider: {provider}"));
    }
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("API key is empty".to_string());
    }
    Ok(trimmed)
}

/// Whether Claude Code's `statusLine` is wired to Balanze, free, or taken by
/// another command. Serialized to the frontend as `{ status, command,
/// replaced_command }`.
#[derive(serde::Serialize)]
pub struct StatuslineWire {
    /// `"wired"` (ours) | `"unwired"` (free) | `"occupied"` (another command).
    status: &'static str,
    /// The occupying command when `status == "occupied"`, else `null`.
    command: Option<String>,
    /// The foreign command Balanze displaced (from Balanze settings), if any.
    /// Non-null means a restore is available via `restore_statusline`.
    replaced_command: Option<String>,
}

/// Report whether Claude Code's `statusLine` is wired to Balanze.
#[tauri::command]
pub async fn get_statusline_status() -> Result<StatuslineWire, String> {
    run_blocking(|| {
        let path = settings_path_or_default().map_err(|e| e.to_string())?;
        let status = read_wire_status(&path).map_err(|e| e.to_string())?;
        statusline_wire(status, settings::load())
    })
    .await
}

fn statusline_wire(
    status: WireStatus,
    loaded: Result<Settings, settings::SettingsError>,
) -> Result<StatuslineWire, String> {
    let replaced_command = loaded
        .map_err(|e| format!("Could not determine whether a status line backup exists: {e}"))?
        .statusline
        .replaced_command;
    Ok(match status {
        WireStatus::WiredToBalanze => StatuslineWire {
            status: "wired",
            command: None,
            replaced_command,
        },
        WireStatus::Unwired => StatuslineWire {
            status: "unwired",
            command: None,
            replaced_command,
        },
        WireStatus::OccupiedBy(cmd) => StatuslineWire {
            status: "occupied",
            command: Some(cmd),
            replaced_command,
        },
    })
}

/// Replace a foreign `statusLine.command` with Balanze's, backing the foreign
/// command up to `settings.statusline.replaced_command` so it can be restored
/// later. If the statusLine is already Balanze's or unwired, wires it directly.
/// Provider-agnostic: keys only off `OccupiedBy(cmd)` - never reads or touches
/// the foreign tool's own config files.
#[tauri::command]
pub async fn replace_statusline() -> Result<(), String> {
    run_blocking(|| {
        let path = settings_path_or_default().map_err(|e| e.to_string())?;
        replace_statusline_with_backup(&path, STATUSLINE_INVOCATION)
            .map_err(|error| error.to_string())?;
        Ok(())
    })
    .await
}

/// Restore the foreign `statusLine.command` that Balanze displaced via
/// `replace_statusline`: write the backup back (or unwire Balanze's own line if
/// the backup is `None`), then clear the backup. If a foreign command now
/// occupies the stanza (one Balanze did not displace), it is left untouched and
/// the backup is KEPT, surfaced as an error to the caller.
#[tauri::command]
pub async fn restore_statusline() -> Result<(), String> {
    run_blocking(|| {
        let path = settings_path_or_default().map_err(|e| e.to_string())?;
        match restore_statusline_from_backup(&path).map_err(|error| error.to_string())? {
            RestoreOutcome::Refused { .. } => Err(
                "Claude Code's statusLine is set to another command; not overwriting it. Your backup is kept."
                    .to_string(),
            ),
            RestoreOutcome::Restored(_)
            | RestoreOutcome::AlreadyRestored(_)
            | RestoreOutcome::Unwired
            | RestoreOutcome::NothingToDo => Ok(()),
        }
    })
    .await
}

/// Wire (`wired = true`) or unwire (`wired = false`) Balanze's `statusLine` in
/// Claude Code's `settings.json`. No-clobber: refuses to overwrite a stanza set
/// to another command, and only removes the stanza when it is ours.
#[tauri::command]
pub async fn set_statusline_wired(wired: bool) -> Result<(), String> {
    run_blocking(move || {
        let path = settings_path_or_default().map_err(|e| e.to_string())?;
        let status = read_wire_status(&path).map_err(|e| e.to_string())?;
        match plan_statusline_action(wired, &status) {
            StatuslineAction::Wire => {
                wire_statusline(&path, STATUSLINE_INVOCATION).map_err(|e| e.to_string())
            }
            StatuslineAction::Unwire => unwire_statusline(&path).map_err(|e| e.to_string()),
            StatuslineAction::NoOp => Ok(()),
            StatuslineAction::RefuseOccupied(cmd) => Err(format!(
                "Claude Code's statusLine is set to another command ({cmd}); not overwriting it"
            )),
        }
    })
    .await
}

#[derive(Debug, PartialEq)]
enum StatuslineAction {
    Wire,
    Unwire,
    NoOp,
    RefuseOccupied(String),
}

/// Pure no-clobber policy: given the requested wired state and the current
/// status, decide the action. Balanze only ever writes or removes its own
/// stanza - never overwrites or strips another tool's `statusLine`.
fn plan_statusline_action(wired: bool, status: &WireStatus) -> StatuslineAction {
    match (wired, status) {
        // Don't overwrite someone else's command.
        (true, WireStatus::OccupiedBy(cmd)) => StatuslineAction::RefuseOccupied(cmd.clone()),
        // Unwired or already ours: (re)wire - idempotent.
        (true, _) => StatuslineAction::Wire,
        // Only remove a stanza we own.
        (false, WireStatus::WiredToBalanze) => StatuslineAction::Unwire,
        // Not ours / absent: nothing to remove.
        (false, _) => StatuslineAction::NoOp,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SETTINGS_TRANSITION_TIMEOUT, StatuslineAction, WatcherReload,
        apply_settings_live_with_timeout, plan_statusline_action, prepare_api_key,
    };
    use claude_statusline::WireStatus;

    #[test]
    fn watcher_restart_depends_on_polling_settings_or_explicit_credentials_change() {
        let current = settings::Settings::default();
        let (applied, _) = tokio::sync::oneshot::channel();
        let mut transition = super::SettingsTransition {
            settings: current.clone(),
            restart_watchers: false,
            applied,
        };
        assert!(!transition.requires_restart(&current));
        transition.settings.tray.mode = settings::TrayMode::Combined;
        transition.settings.tray.show_percentages = true;
        assert!(!transition.requires_restart(&current));
        transition.restart_watchers = true;
        assert!(transition.requires_restart(&current));
        transition.restart_watchers = false;
        transition.settings.oauth_poll_interval_secs += 1;
        assert!(transition.requires_restart(&current));
        transition.settings = current.clone();
        transition.settings.providers.anthropic_enabled = !current.providers.anthropic_enabled;
        assert!(transition.requires_restart(&current));
        transition.settings = current.clone();
        transition.settings.providers.codex_enabled = !current.providers.codex_enabled;
        assert!(transition.requires_restart(&current));
        transition.settings = current.clone();
        transition.settings.providers.openai_enabled = !current.providers.openai_enabled;
        assert!(transition.requires_restart(&current));
    }

    #[test]
    fn clamp_popover_height_bounds() {
        use super::{POPOVER_MAX_H, POPOVER_MIN_H, clamp_popover_height};
        assert_eq!(clamp_popover_height(10), POPOVER_MIN_H);
        assert_eq!(clamp_popover_height(99_999), POPOVER_MAX_H);
        let mid = (POPOVER_MIN_H + POPOVER_MAX_H) / 2;
        assert_eq!(clamp_popover_height(mid), mid);
    }

    #[test]
    fn resized_outer_height_uses_requested_logical_height() {
        assert_eq!(super::resized_outer_height(333, 1.0), 333);
        assert_eq!(super::resized_outer_height(333, 1.5), 500);
        assert_eq!(super::resized_outer_height(333, 2.0), 666);
    }

    #[test]
    fn prepare_api_key_rejects_unknown_provider() {
        let err = prepare_api_key("anthropic", "sk-anything").unwrap_err();
        assert!(err.contains("unsupported provider"));
    }

    #[test]
    fn prepare_api_key_rejects_empty_or_whitespace() {
        assert!(prepare_api_key("openai", "").is_err());
        assert!(prepare_api_key("openai", "   ").is_err());
    }

    #[test]
    fn prepare_api_key_trims_valid_key() {
        assert_eq!(
            prepare_api_key("openai", "  sk-admin-xyz  ").unwrap(),
            "sk-admin-xyz"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn blocking_operations_run_on_blocking_worker() {
        let runtime_thread = std::thread::current().id();
        let worker_thread = super::run_blocking(|| Ok(std::thread::current().id()))
            .await
            .unwrap();
        assert_ne!(runtime_thread, worker_thread);
    }

    #[test]
    fn statusline_backup_read_failure_reaches_the_settings_view() {
        let error = settings::SettingsError::Malformed {
            path: "settings.json".into(),
            reason: "invalid JSON".into(),
        };
        let result = super::statusline_wire(super::WireStatus::WiredToBalanze, Err(error));
        let message = result
            .err()
            .expect("unreadable backup must reject status query");
        assert!(message.contains("whether a status line backup exists"));
        assert!(message.contains("invalid JSON"));
    }

    #[tokio::test]
    async fn settings_transition_ack_has_a_bounded_wait() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let reload = WatcherReload::new(tx);
        let result = apply_settings_live_with_timeout(
            &reload,
            settings::Settings::default(),
            false,
            std::time::Duration::from_millis(10),
        )
        .await;

        assert_eq!(
            result.unwrap_err(),
            "Settings saved, but live application is unconfirmed because the transition timed out."
        );
        assert_eq!(SETTINGS_TRANSITION_TIMEOUT.as_secs(), 15);
        let queued = rx.try_recv().expect("transition queued before timeout");
        assert!(
            queued.applied.send(Ok(())).is_err(),
            "late acknowledgement has no waiting caller"
        );
    }

    #[tokio::test]
    async fn transition_timeout_can_leave_the_transition_unsent() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let permit = tx.reserve().await.unwrap();
        let reload = WatcherReload::new(tx.clone());
        let error = apply_settings_live_with_timeout(
            &reload,
            settings::Settings::default(),
            false,
            std::time::Duration::from_millis(10),
        )
        .await
        .unwrap_err();
        assert!(error.contains("Settings saved, but live application is unconfirmed"));
        drop(permit);
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));
    }

    #[tokio::test]
    async fn published_settings_are_applied_before_reporting_sync_failure() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let reload = WatcherReload::new(tx);
        let updated = settings::Settings {
            oauth_poll_interval_secs: 900,
            ..Default::default()
        };
        let expected = updated.clone();
        let supervisor = tokio::spawn(async move {
            let transition = rx.recv().await.unwrap();
            assert_eq!(transition.settings, expected);
            transition.applied.send(Ok(())).unwrap();
        });
        let error = super::commit_settings_live(&reload, false, move || {
            Ok((
                updated,
                Some(std::io::Error::other("injected parent sync failure")),
            ))
        })
        .await
        .unwrap_err();
        assert_eq!(
            error,
            "Settings applied, but crash durability could not be confirmed."
        );
        supervisor.await.unwrap();
    }

    #[tokio::test]
    async fn credential_restart_intent_survives_commit_and_live_apply_failure() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let persisted = Arc::new(AtomicBool::new(false));
        let committed = Arc::clone(&persisted);
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let reload = WatcherReload::new(tx);
        let supervisor = tokio::spawn(async move {
            let transition = rx.recv().await.unwrap();
            assert!(
                transition.restart_watchers,
                "unchanged provider flags must not hide a key replacement"
            );
            assert_eq!(transition.settings, settings::Settings::default());
            transition
                .applied
                .send(Err("live apply failed".into()))
                .unwrap();
        });
        let result = super::commit_settings_live(&reload, true, move || {
            committed.store(true, Ordering::SeqCst);
            Ok((settings::Settings::default(), None))
        })
        .await;
        assert_eq!(result.unwrap_err(), "live apply failed");
        assert!(
            persisted.load(Ordering::SeqCst),
            "an IPC error can follow a successful commit"
        );
        supervisor.await.unwrap();
    }

    #[tokio::test]
    async fn a_stuck_settings_command_fails_contenders_instead_of_hanging_them() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        let reload = super::WatcherReload::new(tx);
        // Stands in for a command wedged inside its persist step - on macOS, an
        // unanswered keychain ACL prompt while it holds the settings lock.
        let wedged = reload.sequencer.lock().await;

        let persisted = Arc::new(AtomicBool::new(false));
        let persisted_in_contender = Arc::clone(&persisted);
        let error = super::commit_settings_live_with_timeouts(
            &reload,
            false,
            move || {
                persisted_in_contender.store(true, Ordering::SeqCst);
                Ok((settings::Settings::default(), None))
            },
            std::time::Duration::from_millis(10),
            SETTINGS_TRANSITION_TIMEOUT,
        )
        .await
        .expect_err("the contender cannot acquire the sequencer");

        assert!(
            error.contains("another settings change is still in progress"),
            "unexpected error: {error}"
        );
        assert!(
            !persisted.load(Ordering::SeqCst),
            "a contender that gave up must not have written to settings.json"
        );
        // Before the sequencer existed this wait was bounded by the settings
        // crate's own 5s lock timeout; it must stay bounded.
        assert_eq!(super::SETTINGS_SEQUENCER_TIMEOUT.as_secs(), 20);
        drop(wedged);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_settings_commands_persist_and_apply_in_one_order() {
        use std::sync::{Arc, Mutex};

        // Each command is identified by the value it commits, so the log proves
        // WHICH command persisted and applied, not merely how many did.
        fn settings_with(interval: u32) -> settings::Settings {
            settings::Settings {
                oauth_poll_interval_secs: interval,
                ..Default::default()
            }
        }

        let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let reload = Arc::new(super::WatcherReload::new(tx));

        // Supervisor stand-in. It withholds the first acknowledgment until the
        // test releases it, which is exactly the window in which a second
        // command could otherwise commit to disk and overtake the first.
        let (first_seen_tx, first_seen) = tokio::sync::oneshot::channel();
        let (release_tx, release) = tokio::sync::oneshot::channel();
        let supervisor_log = Arc::clone(&log);
        let supervisor = tokio::spawn(async move {
            let first = rx.recv().await.expect("first transition");
            supervisor_log
                .lock()
                .unwrap()
                .push(format!("apply-{}", first.settings.oauth_poll_interval_secs));
            first_seen_tx.send(()).expect("test still waiting");
            release.await.expect("test releases the first ack");
            first.applied.send(Ok(())).expect("first caller waiting");
            while let Some(next) = rx.recv().await {
                supervisor_log
                    .lock()
                    .unwrap()
                    .push(format!("apply-{}", next.settings.oauth_poll_interval_secs));
                let _ = next.applied.send(Ok(()));
            }
        });

        let first_reload = Arc::clone(&reload);
        let first_log = Arc::clone(&log);
        let first_command = tokio::spawn(async move {
            super::commit_settings_live(&first_reload, false, move || {
                first_log.lock().unwrap().push("persist-1".to_string());
                Ok((settings_with(1), None))
            })
            .await
        });
        first_seen
            .await
            .expect("supervisor received the first transition");

        let second_reload = Arc::clone(&reload);
        let second_log = Arc::clone(&log);
        let second_command = tokio::spawn(async move {
            super::commit_settings_live(&second_reload, false, move || {
                second_log.lock().unwrap().push("persist-2".to_string());
                Ok((settings_with(2), None))
            })
            .await
        });

        // The second command must not even reach its persist step while the
        // first transition is unacknowledged: persisting there is what lets
        // disk order and live-apply order diverge.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(
            *log.lock().unwrap(),
            vec!["persist-1".to_string(), "apply-1".to_string()],
            "the second command persisted before the first finished applying"
        );

        release_tx.send(()).expect("supervisor waiting for release");
        assert_eq!(
            first_command
                .await
                .unwrap()
                .unwrap()
                .oauth_poll_interval_secs,
            1
        );
        assert_eq!(
            second_command
                .await
                .unwrap()
                .unwrap()
                .oauth_poll_interval_secs,
            2
        );

        assert_eq!(
            *log.lock().unwrap(),
            vec!["persist-1", "apply-1", "persist-2", "apply-2"],
            "live settings must never be older than the last committed settings"
        );
        drop(reload);
        supervisor.await.unwrap();
    }

    #[test]
    fn wire_request_wires_when_free_or_ours() {
        assert_eq!(
            plan_statusline_action(true, &WireStatus::Unwired),
            StatuslineAction::Wire
        );
        // Idempotent: re-wiring our own stanza is still a Wire.
        assert_eq!(
            plan_statusline_action(true, &WireStatus::WiredToBalanze),
            StatuslineAction::Wire
        );
    }

    #[test]
    fn wire_request_refuses_to_clobber_another_command() {
        assert_eq!(
            plan_statusline_action(true, &WireStatus::OccupiedBy("other-tool".to_string())),
            StatuslineAction::RefuseOccupied("other-tool".to_string())
        );
    }

    #[test]
    fn unwire_request_only_removes_our_own_stanza() {
        assert_eq!(
            plan_statusline_action(false, &WireStatus::WiredToBalanze),
            StatuslineAction::Unwire
        );
        // Not ours / absent: leave it alone.
        assert_eq!(
            plan_statusline_action(false, &WireStatus::Unwired),
            StatuslineAction::NoOp
        );
        assert_eq!(
            plan_statusline_action(false, &WireStatus::OccupiedBy("other-tool".to_string())),
            StatuslineAction::NoOp
        );
    }
}
