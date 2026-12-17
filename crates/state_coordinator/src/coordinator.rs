//! The `StateCoordinator` actor. Runs in a dedicated tokio task; receives
//! `StateMsg`s on a bounded mpsc channel; owns the in-memory `Snapshot`;
//! notifies a `Sink` for side effects.

use std::sync::Arc;

use anthropic_oauth::ClaudeOAuthSnapshot;
use chrono::Utc;
use claude_cost::PriceTable;
use claude_parser::UsageEvent;
use settings::Settings;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::jsonl::summarize_jsonl;
use crate::messages::{Source, SourcePartial, SourceUpdate, StateMsg, WatcherGeneration};
use crate::sink::Sink;
use crate::sink_file::{SnapshotPublisher, SnapshotWriter, spawn_snapshot_writer};
use crate::snapshot::{
    Snapshot, clear_source, pace_for_snapshot_at, record_error, record_oauth_unavailable,
    statusline_freshness_error,
};

/// Mutable state owned by the coordinator's single tokio task. Grouped
/// into one struct so `handle_msg` takes one `&mut` instead of threading
/// several. Never crosses a thread boundary - only `StateCoordinatorHandle`
/// (a clone of the mpsc `Sender`) is shared.
struct CoordinatorState {
    snapshot: Snapshot,
    active_generation: WatcherGeneration,
    last_settings: Option<Settings>,
    /// Most recent deduped JSONL event slice (from the `ClaudeJsonl` source).
    /// Cached so an OAuth update - which carries the authoritative 5h reset -
    /// can re-derive the window with the correct anchor without the producer
    /// having to re-send the events. `None` until the first JSONL update.
    jsonl_events: Option<Arc<Vec<UsageEvent>>>,
    /// `files_scanned` from the most recent JSONL update, carried alongside
    /// `jsonl_events` so a re-anchor reproduces the same `JsonlSnapshot`.
    files_scanned: usize,
    /// Bundled LiteLLM price table, loaded once at startup. `None` if the
    /// embedded table failed to load (then the cost cell carries an error).
    prices: Option<PriceTable>,
}

/// Default mpsc capacity. AGENTS.md §3.2 mentions a "dropped state-coordinator
/// mpsc message" warning case for senders that use `try_send`; for normal
/// `.send().await` callers, this is the backpressure threshold.
pub const DEFAULT_CHANNEL_CAPACITY: usize = 64;

/// A handle to a running coordinator. Cloning a handle clones its sender,
/// so multiple producers (pollers, tray ticker, Tauri commands) can share
/// one coordinator.
#[derive(Debug, Clone)]
pub struct StateCoordinatorHandle {
    tx: mpsc::Sender<StateMsg>,
}

impl StateCoordinatorHandle {
    /// Send a message to the coordinator. Awaits backpressure if the channel
    /// is full. Returns `Err` only if the coordinator has shut down.
    pub async fn send(&self, msg: StateMsg) -> Result<(), Box<mpsc::error::SendError<StateMsg>>> {
        self.tx.send(msg).await.map_err(Box::new)
    }

    /// Non-blocking send. Returns `Err(TrySendError::Full)` if the channel
    /// is saturated - caller should log and continue rather than queue.
    ///
    /// `TrySendError` is large because it includes the un-sent `StateMsg`
    /// payload; we box it so this `Result` stays cheap at the call site.
    pub fn try_send(&self, msg: StateMsg) -> Result<(), Box<mpsc::error::TrySendError<StateMsg>>> {
        self.tx.try_send(msg).map_err(Box::new)
    }

    /// Read the current snapshot. Convenience wrapper for `Query` with a
    /// oneshot reply channel.
    pub async fn query(&self) -> Result<Snapshot, QueryError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(StateMsg::Query(reply_tx))
            .await
            .map_err(|_| QueryError::CoordinatorClosed)?;
        reply_rx.await.map_err(|_| QueryError::CoordinatorClosed)
    }

    /// Apply settings for a watcher generation and await the actor's
    /// acknowledgment. Polling changes require joining the prior generation
    /// before applying and spawning replacements. Presentation-only changes
    /// retain the active generation and its pollers.
    pub async fn transition_settings(
        &self,
        settings: Settings,
        generation: WatcherGeneration,
    ) -> Result<(), QueryError> {
        let (applied, confirmed) = oneshot::channel();
        self.tx
            .send(StateMsg::SettingsChanged {
                settings: Box::new(settings),
                generation,
                applied,
            })
            .await
            .map_err(|_| QueryError::CoordinatorClosed)?;
        confirmed.await.map_err(|_| QueryError::CoordinatorClosed)
    }
}

/// Errors that can surface from acknowledged coordinator operations.
#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    /// The coordinator's tokio task has exited - usually because all handle
    /// clones were dropped (graceful shutdown) or the task panicked.
    #[error("coordinator task has shut down")]
    CoordinatorClosed,
}

/// Spawn the coordinator actor on the current tokio runtime.
///
/// Returns `(handle, join)`:
/// - `handle` - clone to get more senders.
/// - `join` - the JoinHandle for the spawned task. AGENTS.md §3.2 says
///   long-running tasks should be supervised with this in a `tokio::select!`.
///   Tests can drop the handle to shut down the coordinator and await `join`.
pub fn spawn<S: Sink>(sink: S) -> (StateCoordinatorHandle, JoinHandle<()>) {
    spawn_internal(sink, DEFAULT_CHANNEL_CAPACITY, None)
}

/// Spawn the coordinator, transparently teeing snapshots to the on-disk
/// `snapshot.json` when a data-dir path is resolvable.
///
/// When [`snapshot_file_path`](crate::snapshot_file::snapshot_file_path) yields
/// a path, a dedicated coalescing writer publishes snapshots without blocking
/// the actor. When it cannot be resolved, we warn once and use only the
/// supplied sink.
pub fn spawn_with_optional_file<S: Sink>(sink: S) -> (StateCoordinatorHandle, JoinHandle<()>) {
    match crate::snapshot_file::snapshot_file_path() {
        Some(path) => {
            let writer = spawn_snapshot_writer(path);
            spawn_internal(sink, DEFAULT_CHANNEL_CAPACITY, Some(writer))
        }
        None => {
            tracing::warn!(
                "could not resolve snapshot.json path; cross-provider statusline will fall back to Claude-only"
            );
            spawn(sink)
        }
    }
}

/// Same as `spawn` but with a custom channel capacity (used by the saturation
/// test).
#[cfg(test)]
fn spawn_with_capacity<S: Sink>(
    sink: S,
    capacity: usize,
) -> (StateCoordinatorHandle, JoinHandle<()>) {
    spawn_internal(sink, capacity, None)
}

struct PublishingSink<S> {
    inner: S,
    publisher: Option<SnapshotPublisher>,
}

impl<S: Sink> Sink for PublishingSink<S> {
    fn on_settings(&mut self, settings: &Settings) {
        self.inner.on_settings(settings);
    }
    fn on_snapshot(&mut self, snapshot: &Snapshot) {
        if let Some(publisher) = &mut self.publisher {
            publisher.publish(snapshot);
        }
        self.inner.on_snapshot(snapshot);
    }

    fn on_degraded(&mut self, source: Source, error: &str) {
        self.inner.on_degraded(source, error);
    }

    fn on_refresh(&mut self, snapshot: &Snapshot) {
        self.inner.on_refresh(snapshot);
    }

    fn on_snapshot_durable(&mut self, snapshot: &Snapshot) {
        if let Some(publisher) = &mut self.publisher {
            publisher.publish(snapshot);
        }
        self.inner.on_snapshot_durable(snapshot);
    }
}

fn spawn_internal<S: Sink>(
    sink: S,
    capacity: usize,
    file_writer: Option<(SnapshotPublisher, SnapshotWriter)>,
) -> (StateCoordinatorHandle, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<StateMsg>(capacity);
    let (publisher, writer) = file_writer.unzip();
    let sink = PublishingSink {
        inner: sink,
        publisher,
    };
    let join = tokio::spawn(run_loop(rx, sink, writer));
    (StateCoordinatorHandle { tx }, join)
}

#[cfg(test)]
fn spawn_with_test_writer<S: Sink>(
    sink: S,
    writer: (SnapshotPublisher, SnapshotWriter),
) -> (StateCoordinatorHandle, JoinHandle<()>) {
    spawn_internal(sink, DEFAULT_CHANNEL_CAPACITY, Some(writer))
}

async fn run_loop<S: Sink>(
    mut rx: mpsc::Receiver<StateMsg>,
    mut sink: S,
    writer: Option<SnapshotWriter>,
) {
    // Load the bundled LiteLLM price table once for the coordinator's lifetime.
    // The table is embedded and never changes; a load failure (corrupt embed -
    // shouldn't happen on a release build) degrades only the cost cell, not the
    // window.
    let prices = match claude_cost::load_bundled_prices() {
        Ok(p) => Some(p),
        Err(e) => {
            tracing::error!(
                "state_coordinator: bundled price table failed to load ({e}); \
                 anthropic_api_cost will report an error on each JSONL update"
            );
            None
        }
    };
    let now = Utc::now();
    let mut state = CoordinatorState {
        snapshot: Snapshot::empty(now),
        active_generation: 0,
        last_settings: None,
        jsonl_events: None,
        files_scanned: 0,
        prices,
    };
    while let Some(msg) = rx.recv().await {
        handle_msg(&mut state, &mut sink, msg);
    }
    // Drop the final publisher before joining the writer. Closing the watch
    // channel tells it to flush or report the last pending snapshot.
    drop(sink);
    if let Some(writer) = writer {
        writer.shutdown().await;
    }
    tracing::debug!("state_coordinator: channel closed, shutting down");
}

fn handle_msg<S: Sink>(state: &mut CoordinatorState, sink: &mut S, msg: StateMsg) {
    match msg {
        StateMsg::Update(SourceUpdate {
            generation,
            source,
            result: _,
        }) if generation != state.active_generation => {
            tracing::debug!(
                "state_coordinator: ignoring stale {source:?} update from generation {generation}; active generation is {}",
                state.active_generation
            );
        }
        StateMsg::Update(SourceUpdate {
            generation: _,
            source,
            result,
        }) => match result {
            Ok(partial) => {
                // Defensive: `partial.source()` and `source` should agree.
                // If they don't, trust the variant of `partial` (it carries
                // the data) and warn.
                if partial.source() != source {
                    tracing::warn!(
                        "state_coordinator: Update.source {source:?} disagrees with payload {:?}; using payload",
                        partial.source()
                    );
                }
                let now = Utc::now();
                let derived_cost_error = apply_partial(state, partial, now);
                state.snapshot.fetched_at = now;
                let freshness_errors = record_new_quota_freshness_errors(state, now);
                recompute_pace_at(state, now);
                sink.on_snapshot(&state.snapshot);
                // The JSONL-derived cost can fail (no price table) inside an
                // otherwise-successful JSONL/OAuth merge. Its error slot is set
                // in the snapshot above; also surface it on the degraded-state
                // channel so sinks emitting `degraded_state` don't miss it.
                if let Some(err) = derived_cost_error {
                    sink.on_degraded(Source::AnthropicApiCost, &err);
                }
                for (source, err) in freshness_errors {
                    sink.on_degraded(source, &err);
                }
            }
            Err(err) => {
                let now = Utc::now();
                // Age retained feeds at the same clock anchor as pace. The
                // incoming failure takes precedence over a freshness diagnosis
                // for that source, including its degraded notification.
                let freshness_errors = record_new_quota_freshness_errors(state, now);
                record_error(&mut state.snapshot, source, &err);
                recompute_pace_at(state, now);
                // Error slots are part of the durable Snapshot contract, but
                // source values did not change; stale pace is removed. Publish to durability;
                // presentation sinks receive the dedicated degraded event.
                sink.on_snapshot_durable(&state.snapshot);
                sink.on_degraded(source, &err);
                for (other_source, freshness_error) in freshness_errors {
                    if other_source != source {
                        sink.on_degraded(other_source, &freshness_error);
                    }
                }
            }
        },
        StateMsg::Query(reply) => {
            // Receiver dropped → caller gave up; nothing to do.
            let _ = reply.send(state.snapshot.clone());
        }
        StateMsg::Refresh => {
            // Re-notify with current state. Sinks that need to repaint will
            // do so; sinks that dedup against `last_painted` will no-op.
            let now = Utc::now();
            let freshness_errors = record_new_quota_freshness_errors(state, now);
            recompute_pace_at(state, now);
            if !freshness_errors.is_empty() {
                sink.on_snapshot_durable(&state.snapshot);
            }
            sink.on_refresh(&state.snapshot);
            for (source, err) in freshness_errors {
                sink.on_degraded(source, &err);
            }
        }
        StateMsg::SettingsChanged {
            settings: s,
            generation,
            applied,
        } => {
            // Live-apply preferences. The host replaces watchers for polling
            // changes and retains them for presentation-only changes. We own the Snapshot, so
            // we reset the cell of any now-disabled provider and repaint. A
            // re-enabled provider isn't touched - its poller repopulates it.
            let p = &s.providers;
            if !p.anthropic_enabled {
                clear_source(&mut state.snapshot, Source::ClaudeOAuth);
                state.snapshot.pace.clear();
            }
            // OpenAI keeps polling under a `BALANZE_OPENAI_KEY` env override even
            // with the toggle off, so don't clear a cell that's about to
            // repopulate - mirror the watcher's spawn gate.
            if !p.openai_enabled && !openai_env_key_present() {
                clear_source(&mut state.snapshot, Source::OpenAiCosts);
            }
            if !p.codex_enabled {
                clear_source(&mut state.snapshot, Source::CodexQuota);
            }
            sink.on_settings(&s);
            state.last_settings = Some(*s);
            state.active_generation = generation;
            let now = Utc::now();
            let freshness_errors = record_new_quota_freshness_errors(state, now);
            recompute_pace_at(state, now);
            sink.on_snapshot(&state.snapshot);
            for (source, err) in freshness_errors {
                sink.on_degraded(source, &err);
            }
            // The supervisor waits for this before acknowledging the command
            // and, on polling changes, before spawning replacement pollers.
            // A dropped receiver means the caller went away after the state was
            // still applied, so there is nothing to roll back.
            let _ = applied.send(());
        }
        StateMsg::SourceUnavailable {
            generation,
            source,
            reason: _,
        } if generation != state.active_generation => {
            tracing::debug!(
                "state_coordinator: ignoring stale {source:?} unavailable update from generation {generation}; active generation is {}",
                state.active_generation
            );
        }
        StateMsg::SourceUnavailable {
            generation: _,
            source,
            reason,
        } => match source {
            Source::ClaudeOAuth => {
                // Neutral "not configured" state, NOT an error: set the marker,
                // drop any stale OAuth data/error, recompute pace from any live
                // statusline source, and repaint via on_snapshot. OAuth absence
                // is never degraded; an independently detected stale statusline
                // still emits its own degradation below.
                record_oauth_unavailable(&mut state.snapshot, &reason);
                let now = Utc::now();
                let freshness_errors = record_new_quota_freshness_errors(state, now);
                recompute_pace_at(state, now);
                sink.on_snapshot(&state.snapshot);
                for (source, err) in freshness_errors {
                    sink.on_degraded(source, &err);
                }
            }
            other => {
                tracing::debug!(
                    "state_coordinator: SourceUnavailable for {other:?} not modeled; ignoring"
                );
            }
        },
    }
}

/// True if a non-empty `BALANZE_OPENAI_KEY` env override is set. Mirrors the
/// watcher's spawn gate so cell-clearing and polling agree on whether OpenAI is
/// active despite the toggle.
fn openai_env_key_present() -> bool {
    std::env::var("BALANZE_OPENAI_KEY").is_ok_and(|v| !v.trim().is_empty())
}

/// Apply one successful source partial to the snapshot. The coordinator is the
/// sole writer of the in-memory `Snapshot` (AGENTS.md §4 #7), so all mutation
/// is centralized here rather than in a free `merge_partial`.
///
/// Four sources write their cell + clear their own error slot directly.
/// `ClaudeJsonl` is special: it carries raw events, not a finished snapshot, so
/// the coordinator derives the window + cost via [`recompute_jsonl_cells`],
/// anchoring the window to the OAuth 5h reset. `ClaudeOAuth` also triggers a
/// re-derive, because a new reset changes that anchor.
///
/// Returns `Some(err)` if the derived cost failed during this update, so
/// `handle_msg` can fire `Sink::on_degraded(AnthropicApiCost, ..)`.
#[must_use]
fn apply_partial(
    state: &mut CoordinatorState,
    partial: SourcePartial,
    now: chrono::DateTime<Utc>,
) -> Option<String> {
    match partial {
        SourcePartial::ClaudeOAuth(o) => {
            state.snapshot.claude_oauth = Some(o);
            state.snapshot.claude_oauth_error = None;
            // A successful fetch means Claude Code is present after all - clear
            // any "not configured" marker a prior startup probe set.
            state.snapshot.claude_oauth_unavailable = None;
            // The OAuth feed carries the authoritative 5h reset; re-anchor the
            // cached JSONL window so the live path matches the one-shot CLI.
            recompute_jsonl_cells(state)
        }
        SourcePartial::ClaudeJsonl(input) => {
            state.jsonl_events = Some(input.events);
            state.files_scanned = input.files_scanned;
            // A fresh successful scan clears the JSONL error slot.
            state.snapshot.claude_jsonl_error = None;
            recompute_jsonl_cells(state)
        }
        SourcePartial::CodexQuota(q) => {
            state.snapshot.codex_quota = Some(q);
            state.snapshot.codex_quota_error = None;
            None
        }
        SourcePartial::OpenAiCosts(c) => {
            state.snapshot.openai = Some(c);
            state.snapshot.openai_error = None;
            None
        }
        SourcePartial::ClaudeStatusline(p) => {
            // Freshness guard: the watcher emits whatever is on disk (initial
            // read, notify debounce, AND the safety poll re-read) with no age
            // check. When another tool owns the single `statusLine` slot,
            // Balanze's writer never refreshes the file, so the payload freezes
            // while `captured_at` stays put. Compare against `Utc::now()` here -
            // the sole ingest choke point all three emit sites converge on - so
            // a stale payload is marked regardless of which path delivered it,
            // and the safety-poll re-emit re-runs this every cycle so the marker
            // self-heals once the producer resumes writing.
            // Fresh iff the age is within `[0, threshold]`. A NEGATIVE age
            // (captured_at in the future - the clock moved backward after the
            // write, or skew) is untrustworthy: an upper-bound-only check would
            // clear the marker and let a since-frozen payload read as live until
            // wall-clock reached `captured_at + threshold`. Treat it as not-fresh
            // and fall back to the live source instead. Keep the payload either
            // way (stale-with-indicator, AGENTS.md §3.2); the marker lights
            // `degraded['claude_statusline']` in the UI (OAuth-fallback cue +
            // banner) and trips the tray's `is_degraded` -> Warn path, so nothing
            // renders it as live.
            let captured_at = p.captured_at;
            state.snapshot.claude_statusline = Some(p);
            state.snapshot.claude_statusline_error = statusline_freshness_error(captured_at, now);
            None
        }
    }
}

/// Re-derive the two JSONL-fed cells (`claude_jsonl` window + `anthropic_api_cost`)
/// from the cached event slice, anchoring the rolling window to the OAuth 5-hour
/// reset when one is known. Called on every JSONL update (fresh events) AND on
/// every OAuth update (the anchor may have changed) - this is the fix for the
/// CLI≢watcher window divergence: both paths now run `summarize_jsonl` with the
/// same anchor. No-op until the first JSONL events arrive.
///
/// Does NOT touch `claude_jsonl_error` (owned by the JSONL update path). It does
/// own `anthropic_api_cost_error`, since that error is purely a function of
/// price-table availability, which it evaluates here.
///
/// Returns `Some(err)` when the derived cost failed (no price table). The caller
/// (`handle_msg`) surfaces it through `Sink::on_degraded` in addition to setting
/// the snapshot's `anthropic_api_cost_error` slot - so sinks that emit the
/// `degraded_state` event (the Tauri UI) don't miss a cost degradation now
/// that the cost is derived here rather than arriving as its own `Err` update.
#[must_use]
fn recompute_jsonl_cells(state: &mut CoordinatorState) -> Option<String> {
    // Cheap Arc clone to drop the borrow on `state.jsonl_events` before we take
    // `&mut state.snapshot` below.
    let events = state.jsonl_events.clone()?;
    let anchor = state
        .snapshot
        .claude_oauth
        .as_ref()
        .and_then(ClaudeOAuthSnapshot::five_hour_reset);
    let cells = summarize_jsonl(
        &events,
        Utc::now(),
        state.files_scanned,
        anchor,
        state.prices.as_ref(),
    );
    state.snapshot.claude_jsonl = Some(cells.jsonl);
    match cells.cost {
        Ok(c) => {
            state.snapshot.anthropic_api_cost = Some(c);
            state.snapshot.anthropic_api_cost_error = None;
            None
        }
        // Keep any prior cost data visible (stale-with-indicator); set the error
        // slot AND return it so the caller can fire `on_degraded`.
        Err(e) => {
            state.snapshot.anthropic_api_cost_error = Some(e.clone());
            Some(e)
        }
    }
}

fn recompute_pace_at(state: &mut CoordinatorState, now: chrono::DateTime<Utc>) {
    state.snapshot.pace = pace_for_snapshot_at(&state.snapshot, now);
}

fn record_new_quota_freshness_errors(
    state: &mut CoordinatorState,
    now: chrono::DateTime<Utc>,
) -> Vec<(Source, String)> {
    let mut errors = Vec::new();
    if !state.snapshot.statusline_timestamp_ineligible()
        && let Some(error) = state.snapshot.statusline_quota_freshness_error(now)
        && state.snapshot.claude_statusline_error.as_ref() != Some(&error)
    {
        state.snapshot.claude_statusline_error = Some(error.clone());
        errors.push((Source::ClaudeStatusline, error));
    }
    if state.snapshot.claude_oauth_error.is_none()
        && let Some(error) = state.snapshot.oauth_quota_freshness_error(now)
    {
        state.snapshot.claude_oauth_error = Some(error.clone());
        errors.push((Source::ClaudeOAuth, error));
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{ClaudeJsonlInput, Source, SourcePartial, SourceUpdate};
    use crate::sink::{NullSink, Sink};
    use crate::snapshot::{Snapshot, WindowPace};
    use crate::test_support::{
        fixture_now, oauth_snapshot, oauth_snapshot_with_reset, openai_costs, sample_events,
    };
    use chrono::Duration;
    use std::path::Path;
    use std::sync::{Arc, Condvar, Mutex};

    #[test]
    fn idle_refresh_marks_oauth_stale_once_without_advancing_source_timestamps() {
        for expired_reset in [false, true] {
            let now = Utc::now();
            let mut state = test_state(now - Duration::minutes(1));
            let mut oauth = live_oauth_snapshot();
            oauth.fetched_at = now - Duration::minutes(if expired_reset { 1 } else { 16 });
            if expired_reset {
                oauth.cadences[0].resets_at = now - Duration::seconds(1);
            }
            let source_time = oauth.fetched_at;
            state.snapshot.claude_oauth = Some(oauth);
            let merge_time = state.snapshot.fetched_at;
            let mut sink = RecordingSink::default();
            handle_msg(&mut state, &mut sink, StateMsg::Refresh);
            let snap = sink.last_snapshot().unwrap();
            assert_eq!(snap.fetched_at, merge_time);
            assert_eq!(snap.claude_oauth.as_ref().unwrap().fetched_at, source_time);
            assert!(snap.claude_oauth_error.is_some());
            assert!(snap.pace.is_empty());
            assert!(matches!(
                snap.anthropic_quota_source(),
                Some(crate::AnthropicQuotaSource::OAuth { stale: true, .. })
            ));
            assert_eq!(sink.error_count(), 1);
            handle_msg(&mut state, &mut sink, StateMsg::Refresh);
            assert_eq!(
                sink.error_count(),
                1,
                "unchanged degradation is not re-emitted"
            );
            handle_msg(
                &mut state,
                &mut sink,
                StateMsg::Update(SourceUpdate {
                    generation: 0,
                    source: Source::ClaudeOAuth,
                    result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
                }),
            );
            assert!(state.snapshot.claude_oauth_error.is_none());
            assert!(!state.snapshot.pace.is_empty());
        }
    }

    /// Test sink: records every event so the test can assert on them.
    #[derive(Debug, Default, Clone)]
    struct RecordingSink {
        inner: Arc<Mutex<RecordingInner>>,
    }
    #[derive(Debug, Default)]
    struct RecordingInner {
        snapshots: Vec<Snapshot>,
        durable_snapshots: Vec<Snapshot>,
        errors: Vec<(Source, String)>,
    }
    impl RecordingSink {
        fn snapshot_count(&self) -> usize {
            self.inner.lock().unwrap().snapshots.len()
        }
        fn error_count(&self) -> usize {
            self.inner.lock().unwrap().errors.len()
        }
        fn last_error(&self) -> Option<(Source, String)> {
            self.inner.lock().unwrap().errors.last().cloned()
        }
        fn last_snapshot(&self) -> Option<Snapshot> {
            self.inner.lock().unwrap().snapshots.last().cloned()
        }
    }
    impl Sink for RecordingSink {
        fn on_snapshot_durable(&mut self, snapshot: &Snapshot) {
            self.inner
                .lock()
                .unwrap()
                .durable_snapshots
                .push(snapshot.clone());
        }
        fn on_snapshot(&mut self, snapshot: &Snapshot) {
            self.inner.lock().unwrap().snapshots.push(snapshot.clone());
        }
        fn on_degraded(&mut self, source: Source, error: &str) {
            self.inner
                .lock()
                .unwrap()
                .errors
                .push((source, error.to_string()));
        }
    }

    async fn apply_settings(
        handle: &StateCoordinatorHandle,
        settings: Settings,
        generation: WatcherGeneration,
    ) {
        handle
            .transition_settings(settings, generation)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn update_msg_merges_data_and_notifies_sink() {
        let sink = RecordingSink::default();
        let (handle, _join) = spawn(sink.clone());

        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
            }))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert!(snap.claude_oauth.is_some());
        assert!(snap.claude_oauth_error.is_none());
        // Sink saw exactly one on_snapshot (from the Update).
        assert_eq!(sink.snapshot_count(), 1);
        assert_eq!(sink.error_count(), 0);
    }

    #[tokio::test]
    async fn update_msg_with_err_records_error_and_calls_on_degraded() {
        let sink = RecordingSink::default();
        let (handle, _join) = spawn(sink.clone());

        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::OpenAiCosts,
                result: Err("network unreachable".to_string()),
            }))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert_eq!(snap.openai_error.as_deref(), Some("network unreachable"));
        assert!(snap.openai.is_none(), "no data on error");
        assert_eq!(sink.snapshot_count(), 0);
        assert_eq!(sink.error_count(), 1);
        let (src, msg) = sink.last_error().unwrap();
        assert_eq!(src, Source::OpenAiCosts);
        assert_eq!(msg, "network unreachable");
    }

    /// Build a statusLine partial stamped `captured_at`, with a single 5h
    /// window so a consumer that (wrongly) trusted it as live would show 62%.
    fn statusline_update(captured_at: chrono::DateTime<Utc>) -> SourceUpdate {
        use claude_statusline::{
            RateLimits, RateWindow, StatuslineFilePayload, StatuslineSnapshot,
        };
        let payload = StatuslineFilePayload::new(
            StatuslineSnapshot {
                rate_limits: Some(RateLimits {
                    windows: vec![RateWindow {
                        key: "five_hour".to_string(),
                        label: "5-hour".to_string(),
                        used_percent: 62.0,
                        resets_at: captured_at + Duration::hours(2),
                    }],
                }),
                session_cost_micro_usd: Some(3_420_000),
                claude_code_version: None,
                model_display_name: None,
                context_used_percent: None,
            },
            captured_at,
        );
        SourceUpdate {
            generation: 0,
            source: Source::ClaudeStatusline,
            result: Ok(SourcePartial::ClaudeStatusline(payload)),
        }
    }

    // Actor tests use the real clock; fixed-date fixtures now correctly age out.
    fn live_oauth_snapshot() -> ClaudeOAuthSnapshot {
        let now = Utc::now();
        let mut oauth = oauth_snapshot();
        oauth.fetched_at = now - Duration::seconds(1);
        oauth.cadences[0].resets_at = now + Duration::hours(3);
        oauth
    }

    fn live_oauth_snapshot_with_reset(reset: chrono::DateTime<Utc>) -> ClaudeOAuthSnapshot {
        let mut oauth = live_oauth_snapshot();
        oauth.cadences[0].resets_at = reset;
        oauth.cadences[0].utilization_percent = 10.0;
        oauth
    }

    fn test_state(now: chrono::DateTime<Utc>) -> CoordinatorState {
        CoordinatorState {
            snapshot: Snapshot::empty(now),
            active_generation: 0,
            last_settings: None,
            jsonl_events: None,
            files_scanned: 0,
            prices: None,
        }
    }

    fn statusline_payload(
        captured_at: chrono::DateTime<Utc>,
        windows: Option<Vec<claude_statusline::RateWindow>>,
    ) -> claude_statusline::StatuslineFilePayload {
        claude_statusline::StatuslineFilePayload::new(
            claude_statusline::StatuslineSnapshot {
                rate_limits: windows.map(|windows| claude_statusline::RateLimits { windows }),
                session_cost_micro_usd: None,
                claude_code_version: None,
                model_display_name: None,
                context_used_percent: None,
            },
            captured_at,
        )
    }

    fn rate_window(
        key: &str,
        used_percent: f32,
        resets_at: chrono::DateTime<Utc>,
    ) -> claude_statusline::RateWindow {
        claude_statusline::RateWindow {
            key: key.to_string(),
            label: key.to_string(),
            used_percent,
            resets_at,
        }
    }

    fn statusline_that_ages_out_with_oauth_fallback() -> CoordinatorState {
        let now = Utc::now();
        let captured_at = now - Duration::seconds(crate::STATUSLINE_FRESHNESS_SECS + 1);
        let mut state = test_state(now - Duration::seconds(2));
        state.snapshot.claude_oauth = Some(live_oauth_snapshot_with_reset(
            Utc::now() + Duration::hours(3),
        ));
        state.snapshot.claude_oauth.as_mut().unwrap().fetched_at = state.snapshot.fetched_at;
        state.snapshot.claude_statusline = Some(statusline_payload(
            captured_at,
            Some(vec![rate_window(
                "five_hour",
                62.0,
                Utc::now() + Duration::hours(2),
            )]),
        ));
        assert!(matches!(
            state.snapshot.anthropic_quota_source(),
            Some(crate::snapshot::AnthropicQuotaSource::Statusline { .. })
        ));
        state
    }

    #[tokio::test]
    async fn stale_statusline_is_marked_but_payload_retained() {
        // A payload captured 100h ago (the "another tool owns the statusLine
        // slot, file froze" case) must be flagged, not presented as live.
        let (handle, _join) = spawn(NullSink);
        handle
            .send(StateMsg::Update(statusline_update(
                Utc::now() - Duration::hours(100),
            )))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        // Stale-with-indicator: payload retained AND the error slot set so the
        // UI degrade path + tray Warn engage.
        assert!(
            snap.claude_statusline.is_some(),
            "stale payload is retained, not dropped"
        );
        let err = snap
            .claude_statusline_error
            .as_deref()
            .expect("stale payload sets the error slot");
        assert!(err.contains("stale"), "error names staleness: {err}");
    }

    #[tokio::test]
    async fn future_dated_statusline_is_marked() {
        // captured_at ahead of now (clock moved backward after the write) must
        // not clear the marker via the upper-bound-only path - the payload could
        // be frozen yet read as live until wall-clock caught up.
        let (handle, _join) = spawn(NullSink);
        handle
            .send(StateMsg::Update(statusline_update(
                Utc::now() + Duration::hours(100),
            )))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert!(snap.claude_statusline.is_some(), "payload retained");
        let err = snap
            .claude_statusline_error
            .as_deref()
            .expect("future-dated payload sets the error slot");
        assert!(
            err.contains("future-dated"),
            "error names the clock skew: {err}"
        );
    }

    #[tokio::test]
    async fn fresh_statusline_clears_error() {
        // A just-captured payload is live: no error, payload present. Also
        // proves the guard self-heals - a fresh emit after a stale one clears
        // the marker (the safety-poll recovery path).
        let (handle, _join) = spawn(NullSink);
        handle
            .send(StateMsg::Update(statusline_update(
                Utc::now() - Duration::hours(100),
            )))
            .await
            .unwrap();
        handle
            .send(StateMsg::Update(statusline_update(Utc::now())))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert!(snap.claude_statusline.is_some());
        assert!(
            snap.claude_statusline_error.is_none(),
            "fresh payload clears any prior stale marker"
        );
    }

    #[tokio::test]
    async fn query_msg_returns_current_snapshot() {
        let (handle, _join) = spawn(NullSink);
        // Seed the snapshot with one JSONL update (raw events; the coordinator
        // derives the window + cost cells).
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeJsonl,
                result: Ok(SourcePartial::ClaudeJsonl(ClaudeJsonlInput {
                    events: Arc::new(sample_events()),
                    files_scanned: 5,
                })),
            }))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert!(snap.claude_jsonl.is_some());
        assert_eq!(snap.claude_jsonl.as_ref().unwrap().files_scanned, 5);
    }

    #[tokio::test]
    async fn jsonl_update_derives_window_and_cost_cells() {
        let (handle, _join) = spawn(NullSink);
        let mut events = sample_events();
        let now = Utc::now();
        for (index, event) in events.iter_mut().enumerate() {
            event.ts = now - Duration::minutes(index as i64);
        }
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeJsonl,
                result: Ok(SourcePartial::ClaudeJsonl(ClaudeJsonlInput {
                    events: Arc::new(events),
                    files_scanned: 2,
                })),
            }))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        // The coordinator derives BOTH JSONL-fed cells from the raw events.
        assert!(snap.claude_jsonl.is_some(), "window cell derived");
        assert!(snap.claude_jsonl_error.is_none());
        let cost = snap
            .anthropic_api_cost
            .expect("cost cell derived from the same events");
        assert!(
            cost.total_micro_usd > 0,
            "sample models are in the bundled price table"
        );
        assert!(snap.anthropic_api_cost_error.is_none());
    }

    #[tokio::test]
    async fn oauth_update_reanchors_cached_jsonl_window() {
        // The WS1 invariant: the window the watcher path produces must anchor
        // to the OAuth 5h reset (parity with the one-shot CLI), even though
        // JSONL events arrive in a separate message BEFORE the reset is known.
        // A regression here reintroduces the CLI≢watcher divergence.
        let (handle, _join) = spawn(NullSink);

        // 1) JSONL events arrive first - no OAuth yet ⇒ now-relative window.
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeJsonl,
                result: Ok(SourcePartial::ClaudeJsonl(ClaudeJsonlInput {
                    events: Arc::new(sample_events()),
                    files_scanned: 1,
                })),
            }))
            .await
            .unwrap();

        // 2) OAuth arrives with a strictly-future 5h reset.
        let reset = Utc::now() + Duration::minutes(90);
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(oauth_snapshot_with_reset(reset))),
            }))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        let window = snap.claude_jsonl.expect("jsonl cell present").window;
        // Re-anchored: window_start is reset - 5h, NOT now - 5h.
        assert_eq!(
            window.window_start,
            reset - window::DEFAULT_WINDOW,
            "OAuth update must re-anchor the cached JSONL window to reset - 5h"
        );
    }

    #[tokio::test]
    async fn successful_update_clears_only_its_own_error() {
        // Cross-source isolation: a successful merge clears ONLY the merged
        // source's error slot. Migrated from snapshot.rs now that snapshot
        // mutation lives in the coordinator's `apply_partial`.
        let (handle, _join) = spawn(NullSink);

        // Seed two independent errors.
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::OpenAiCosts,
                result: Err("openai 500".to_string()),
            }))
            .await
            .unwrap();
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeJsonl,
                result: Err("jsonl perm denied".to_string()),
            }))
            .await
            .unwrap();

        // A successful JSONL update clears its own error and leaves OpenAI's.
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeJsonl,
                result: Ok(SourcePartial::ClaudeJsonl(ClaudeJsonlInput {
                    events: Arc::new(sample_events()),
                    files_scanned: 1,
                })),
            }))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert!(snap.claude_jsonl.is_some());
        assert!(
            snap.claude_jsonl_error.is_none(),
            "merged source's own error is cleared"
        );
        assert_eq!(
            snap.openai_error.as_deref(),
            Some("openai 500"),
            "an unrelated source's error must be left untouched"
        );
    }

    #[tokio::test]
    async fn source_unavailable_sets_neutral_marker_not_error() {
        let sink = RecordingSink::default();
        let (handle, _join) = spawn(sink.clone());

        handle
            .send(StateMsg::SourceUnavailable {
                generation: 0,
                source: Source::ClaudeOAuth,
                reason: "Claude Code not detected".to_string(),
            })
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert_eq!(
            snap.claude_oauth_unavailable.as_deref(),
            Some("Claude Code not detected")
        );
        assert!(snap.claude_oauth.is_none());
        assert!(
            snap.claude_oauth_error.is_none(),
            "unavailable is neutral, not an error"
        );
        // Repaints via on_snapshot (tray recomputes to Neutral); must NOT fire
        // on_degraded (which would redden the tray and emit degraded_state).
        assert_eq!(sink.snapshot_count(), 1);
        assert_eq!(sink.error_count(), 0);
    }

    #[test]
    fn oauth_unavailable_preserves_fresh_statusline_pace() {
        let now = Utc::now();
        let mut state = test_state(now);
        state.snapshot.claude_statusline = Some(statusline_payload(
            now,
            Some(vec![rate_window(
                "five_hour",
                62.0,
                now + Duration::hours(2),
            )]),
        ));
        recompute_pace_at(&mut state, now);
        let mut sink = RecordingSink::default();

        handle_msg(
            &mut state,
            &mut sink,
            StateMsg::SourceUnavailable {
                generation: 0,
                source: Source::ClaudeOAuth,
                reason: "Claude Code not detected".to_string(),
            },
        );

        let snap = sink.last_snapshot().expect("unavailable emits snapshot");
        assert!(matches!(
            snap.anthropic_quota_source(),
            Some(crate::snapshot::AnthropicQuotaSource::Statusline { .. })
        ));
        assert_eq!(snap.pace.len(), 1);
        assert!((snap.pace[0].used_fraction - 0.62).abs() < 1e-9);
    }

    #[test]
    fn oauth_unavailable_clears_oauth_only_pace() {
        let now = Utc::now();
        let mut state = test_state(now);
        state.snapshot.claude_oauth = Some(oauth_snapshot_with_reset(now + Duration::hours(3)));
        recompute_pace_at(&mut state, now);
        let mut sink = RecordingSink::default();

        handle_msg(
            &mut state,
            &mut sink,
            StateMsg::SourceUnavailable {
                generation: 0,
                source: Source::ClaudeOAuth,
                reason: "Claude Code not detected".to_string(),
            },
        );

        let snap = sink.last_snapshot().expect("unavailable emits snapshot");
        assert!(snap.pace.is_empty());
        assert!(snap.anthropic_quota_source().is_none());
    }

    #[tokio::test]
    async fn successful_oauth_update_clears_unavailable_marker() {
        let (handle, _join) = spawn(NullSink);
        handle
            .send(StateMsg::SourceUnavailable {
                generation: 0,
                source: Source::ClaudeOAuth,
                reason: "Claude Code not detected".to_string(),
            })
            .await
            .unwrap();
        // Claude Code present after all: a successful poll clears the marker.
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
            }))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert!(snap.claude_oauth.is_some());
        assert!(
            snap.claude_oauth_unavailable.is_none(),
            "a successful fetch clears the not-configured marker"
        );
    }

    #[test]
    fn cost_failure_sets_error_and_is_returned_for_on_degraded() {
        // When the bundled price table is unavailable, the JSONL-derived cost
        // fails. `recompute_jsonl_cells` must set `anthropic_api_cost_error` AND
        // return the error so `handle_msg` fires `on_degraded` - the cost
        // degradation must not be silently buried in the snapshot (pre-refactor
        // it arrived as its own `Err` update that reached `on_degraded`).
        let mut state = CoordinatorState {
            snapshot: Snapshot::empty(Utc::now()),
            active_generation: 0,
            last_settings: None,
            jsonl_events: Some(Arc::new(sample_events())),
            files_scanned: 1,
            prices: None, // bundled table "unavailable"
        };

        let returned = recompute_jsonl_cells(&mut state);

        assert!(
            returned.is_some(),
            "cost failure must be returned so the caller can fire on_degraded"
        );
        assert!(
            state.snapshot.anthropic_api_cost_error.is_some(),
            "the error slot is also set on the snapshot"
        );
        assert!(
            state.snapshot.claude_jsonl.is_some(),
            "the window cell is still produced despite the cost failure"
        );
    }

    #[tokio::test]
    async fn refresh_msg_re_notifies_sink_with_current_state() {
        let sink = RecordingSink::default();
        let (handle, _join) = spawn(sink.clone());

        // No data merged; Refresh still re-notifies (sink dedups if it cares).
        handle.send(StateMsg::Refresh).await.unwrap();
        let _ = handle.query().await.unwrap();

        assert_eq!(sink.snapshot_count(), 1, "Refresh should call on_snapshot");
    }

    #[tokio::test]
    async fn refresh_persists_new_quota_freshness_errors_once() {
        for statusline in [false, true] {
            for reset_passed in [false, true] {
                let now = Utc::now();
                let merge_time = now - Duration::minutes(2);
                let source_time = now - Duration::minutes(if reset_passed { 2 } else { 16 });
                let reset = if reset_passed {
                    now - Duration::seconds(1)
                } else {
                    now + Duration::hours(1)
                };
                let mut state = test_state(merge_time);
                if statusline {
                    state.snapshot.claude_statusline = Some(statusline_payload(
                        source_time,
                        Some(vec![rate_window("five_hour", 20.0, reset)]),
                    ));
                } else {
                    let mut oauth = live_oauth_snapshot_with_reset(reset);
                    oauth.fetched_at = source_time;
                    state.snapshot.claude_oauth = Some(oauth);
                }
                recompute_pace_at(&mut state, merge_time);
                assert!(
                    !state.snapshot.pace.is_empty(),
                    "source was current at the last merge"
                );
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("snapshot.json");
                let (publisher, writer) = crate::sink_file::spawn_snapshot_writer(path.clone());
                let inner = RecordingSink::default();
                let mut sink = PublishingSink {
                    inner: inner.clone(),
                    publisher: Some(publisher),
                };
                handle_msg(&mut state, &mut sink, StateMsg::Refresh);
                handle_msg(&mut state, &mut sink, StateMsg::Refresh);
                assert_eq!(
                    inner.snapshot_count(),
                    2,
                    "presentation still refreshes each time"
                );
                assert_eq!(
                    inner.inner.lock().unwrap().durable_snapshots.len(),
                    1,
                    "unchanged refresh must not republish"
                );
                drop(sink);
                writer.shutdown().await;
                let persisted = crate::snapshot_file::read_snapshot_file(&path)
                    .unwrap()
                    .snapshot;
                assert_eq!(persisted.fetched_at, merge_time);
                assert!(persisted.pace.is_empty());
                if statusline {
                    assert!(persisted.claude_statusline_error.is_some());
                    assert_eq!(
                        persisted.claude_statusline.unwrap().captured_at,
                        source_time
                    );
                } else {
                    assert!(persisted.claude_oauth_error.is_some());
                    assert_eq!(persisted.claude_oauth.unwrap().fetched_at, source_time);
                }
            }
        }
    }

    #[test]
    fn failed_update_ages_alternate_quota_and_preserves_incoming_error() {
        for source in [
            Source::ClaudeOAuth,
            Source::ClaudeStatusline,
            Source::OpenAiCosts,
        ] {
            let now = Utc::now();
            let merge_time = now - Duration::minutes(2);
            let captured_at = now - Duration::minutes(16);
            let mut state = test_state(merge_time);
            let mut oauth = live_oauth_snapshot();
            oauth.fetched_at = captured_at;
            state.snapshot.claude_oauth = Some(oauth);
            state.snapshot.claude_statusline = Some(statusline_payload(
                captured_at,
                Some(vec![rate_window(
                    "five_hour",
                    20.0,
                    now + Duration::hours(1),
                )]),
            ));
            recompute_pace_at(&mut state, merge_time);
            assert!(!state.snapshot.pace.is_empty());
            let mut sink = RecordingSink::default();
            handle_msg(
                &mut state,
                &mut sink,
                StateMsg::Update(SourceUpdate {
                    generation: 0,
                    source,
                    result: Err("incoming failure".into()),
                }),
            );
            let observed = sink.inner.lock().unwrap();
            assert_eq!(observed.durable_snapshots.len(), 1);
            let durable = &observed.durable_snapshots[0];
            assert_eq!(durable.fetched_at, merge_time);
            assert!(durable.claude_statusline_error.is_some());
            assert!(durable.claude_oauth_error.is_some());
            assert!(durable.pace.is_empty());
            assert!(matches!(
                durable.anthropic_quota_source(),
                Some(crate::AnthropicQuotaSource::OAuth { stale: true, .. })
            ));
            let incoming = match source {
                Source::ClaudeOAuth => &durable.claude_oauth_error,
                Source::ClaudeStatusline => &durable.claude_statusline_error,
                _ => &durable.openai_error,
            };
            assert_eq!(incoming.as_deref(), Some("incoming failure"));
            assert_eq!(
                observed.errors.iter().filter(|(s, _)| *s == source).count(),
                1
            );
            assert!(
                observed
                    .errors
                    .iter()
                    .any(|(s, error)| *s == source && error == "incoming failure")
            );
        }
    }

    #[tokio::test]
    async fn refresh_repaints_without_publishing_snapshot_file() {
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&writes);
        let write = Arc::new(move |_path: &Path, _payload: &crate::SnapshotFilePayload| {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }) as crate::sink_file::WriteFn;
        let (publisher, writer) =
            crate::sink_file::spawn_snapshot_writer_with("unused".into(), write);
        let inner = RecordingSink::default();
        let mut sink = PublishingSink {
            inner: inner.clone(),
            publisher: Some(publisher),
        };

        handle_msg(&mut test_state(Utc::now()), &mut sink, StateMsg::Refresh);
        drop(sink);
        writer.shutdown().await;

        assert_eq!(inner.snapshot_count(), 1, "presentation still refreshes");
        assert_eq!(
            writes.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "unchanged refresh must not publish snapshot.json"
        );
    }

    #[tokio::test]
    async fn settings_changed_msg_does_not_panic() {
        let (handle, _join) = spawn(NullSink);
        let s = Settings::default();
        apply_settings(&handle, s, 1).await;
        // Followed by a Query to confirm the actor is still alive and processing:
        let _ = handle.query().await.unwrap();
    }

    #[tokio::test]
    async fn committed_tray_preferences_reach_sink_before_snapshot_and_ack() {
        struct OrderedSink(Arc<Mutex<Vec<String>>>);
        impl Sink for OrderedSink {
            fn on_settings(&mut self, settings: &Settings) {
                self.0
                    .lock()
                    .unwrap()
                    .push(format!("settings:{:?}", settings.tray.mode));
            }
            fn on_snapshot(&mut self, _: &Snapshot) {
                self.0.lock().unwrap().push("snapshot".into());
            }
            fn on_degraded(&mut self, _: Source, _: &str) {}
        }
        let events = Arc::new(Mutex::new(Vec::new()));
        // Exercise forwarding through the same wrapper used with durable snapshots.
        let sink = PublishingSink {
            inner: OrderedSink(events.clone()),
            publisher: None,
        };
        let (handle, join) = spawn(sink);
        let mut settings = Settings::default();
        settings.tray.mode = settings::TrayMode::Combined;
        apply_settings(&handle, settings, 1).await;
        assert_eq!(*events.lock().unwrap(), ["settings:Combined", "snapshot"]);
        drop(handle);
        join.await.unwrap();
    }

    #[tokio::test]
    async fn settings_change_clears_disabled_provider_cells() {
        let (handle, _join) = spawn(NullSink);
        // Seed OAuth (also populates `pace`) and OpenAI costs.
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
            }))
            .await
            .unwrap();
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::OpenAiCosts,
                result: Ok(SourcePartial::OpenAiCosts(openai_costs())),
            }))
            .await
            .unwrap();

        let before = handle.query().await.unwrap();
        assert!(before.claude_oauth.is_some());
        assert!(before.openai.is_some());
        assert!(!before.pace.is_empty(), "oauth seeded pace");

        // Disable Anthropic (clears its cell + pace); keep OpenAI enabled so its
        // cell is preserved - proving per-provider isolation of the clear.
        let s = Settings {
            providers: settings::ProviderSettings {
                anthropic_enabled: false,
                openai_enabled: true,
                codex_enabled: true,
            },
            ..Settings::default()
        };
        apply_settings(&handle, s, 1).await;

        let after = handle.query().await.unwrap();
        assert!(
            after.claude_oauth.is_none(),
            "disabled Anthropic cell must be cleared"
        );
        assert!(after.pace.is_empty(), "pace cleared alongside oauth");
        assert!(
            after.openai.is_some(),
            "still-enabled OpenAI cell preserved"
        );
    }

    #[tokio::test]
    async fn only_active_watcher_generation_is_accepted() {
        let (handle, _join) = spawn(NullSink);
        apply_settings(&handle, Settings::default(), 1).await;

        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
            }))
            .await
            .unwrap();
        assert!(handle.query().await.unwrap().claude_oauth.is_none());

        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 1,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
            }))
            .await
            .unwrap();
        assert!(handle.query().await.unwrap().claude_oauth.is_some());
    }

    #[tokio::test]
    async fn disabling_provider_rejects_late_update_from_old_generation() {
        let (handle, _join) = spawn(NullSink);
        apply_settings(&handle, Settings::default(), 1).await;
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 1,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
            }))
            .await
            .unwrap();
        assert!(handle.query().await.unwrap().claude_oauth.is_some());

        let disabled = Settings {
            providers: settings::ProviderSettings {
                anthropic_enabled: false,
                ..Settings::default().providers
            },
            ..Settings::default()
        };
        apply_settings(&handle, disabled, 2).await;
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 1,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
            }))
            .await
            .unwrap();

        assert!(handle.query().await.unwrap().claude_oauth.is_none());
    }

    #[tokio::test]
    async fn source_error_transition_is_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("snapshot.json");
        let writer = crate::sink_file::spawn_snapshot_writer(path.clone());
        let (handle, join) = spawn_with_test_writer(NullSink, writer);

        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::OpenAiCosts,
                result: Err("provider unavailable".to_string()),
            }))
            .await
            .unwrap();
        assert_eq!(
            handle.query().await.unwrap().openai_error.as_deref(),
            Some("provider unavailable")
        );
        drop(handle);
        join.await.unwrap();

        let persisted = crate::snapshot_file::read_snapshot_file(&path).unwrap();
        assert_eq!(
            persisted.snapshot.openai_error.as_deref(),
            Some("provider unavailable")
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn blocked_snapshot_write_does_not_block_actor_and_coalesces_latest() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let writes = Arc::new(Mutex::new(Vec::new()));
        let write = {
            let gate = Arc::clone(&gate);
            let entered = Arc::clone(&entered);
            let writes = Arc::clone(&writes);
            Arc::new(move |_path: &Path, payload: &crate::SnapshotFilePayload| {
                {
                    let (lock, ready) = &*entered;
                    *lock.lock().unwrap() = true;
                    ready.notify_all();
                }
                let (lock, ready) = &*gate;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = ready.wait(open).unwrap();
                }
                writes.lock().unwrap().push(
                    payload
                        .snapshot
                        .openai
                        .as_ref()
                        .map_or(-1, |costs| costs.total_micro_usd),
                );
                Ok(())
            }) as crate::sink_file::WriteFn
        };
        let writer = crate::sink_file::spawn_snapshot_writer_with("unused".into(), write);
        let (handle, join) = spawn_with_test_writer(NullSink, writer);

        for total in [1, 2, 3] {
            let mut costs = openai_costs();
            costs.total_micro_usd = total;
            handle
                .send(StateMsg::Update(SourceUpdate {
                    generation: 0,
                    source: Source::OpenAiCosts,
                    result: Ok(SourcePartial::OpenAiCosts(costs)),
                }))
                .await
                .unwrap();
            if total == 1 {
                let (lock, ready) = &*entered;
                let mut is_entered = lock.lock().unwrap();
                while !*is_entered {
                    is_entered = ready.wait(is_entered).unwrap();
                }
            }
        }

        let queried = tokio::time::timeout(std::time::Duration::from_secs(1), handle.query())
            .await
            .expect("query must not wait for disk")
            .unwrap();
        assert_eq!(queried.openai.unwrap().total_micro_usd, 3);

        {
            let (lock, ready) = &*gate;
            *lock.lock().unwrap() = true;
            ready.notify_all();
        }
        drop(handle);
        join.await.unwrap();
        assert_eq!(writes.lock().unwrap().as_slice(), &[1, 3]);
    }

    #[tokio::test]
    async fn settings_change_recomputes_pace() {
        let sink = RecordingSink::default();
        let (handle, _join) = spawn(sink.clone());

        let future_reset = chrono::Utc::now() + chrono::Duration::hours(5);
        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot_with_reset(
                    future_reset,
                ))),
            }))
            .await
            .unwrap();

        let _ = handle.query().await.unwrap();

        assert_eq!(sink.snapshot_count(), 1);
        let first_elapsed = sink.inner.lock().unwrap().snapshots[0]
            .pace
            .iter()
            .find(|wp| wp.key == "five_hour")
            .unwrap()
            .elapsed_fraction;

        // Sleep to let system clock tick forward by at least one full second
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;

        let s = Settings {
            providers: settings::ProviderSettings {
                anthropic_enabled: true,
                openai_enabled: false,
                codex_enabled: false,
            },
            ..Settings::default()
        };
        apply_settings(&handle, s, 1).await;

        let _ = handle.query().await.unwrap();

        assert_eq!(sink.snapshot_count(), 2);
        let second_elapsed = sink.inner.lock().unwrap().snapshots[1]
            .pace
            .iter()
            .find(|wp| wp.key == "five_hour")
            .unwrap()
            .elapsed_fraction;

        assert!(
            second_elapsed > first_elapsed,
            "SettingsChanged must recompute pace, advancing elapsed_fraction (got first: {}, second: {})",
            first_elapsed,
            second_elapsed
        );
    }

    #[tokio::test]
    async fn mpsc_processes_burst_in_order_no_drops() {
        // Tight channel + a burst of updates. Bounded mpsc applies
        // backpressure to senders rather than dropping messages, so all N
        // updates must arrive and the final snapshot reflects the last one.
        let sink = RecordingSink::default();
        let (handle, _join) = spawn_with_capacity(sink.clone(), 4);

        const N: usize = 32;
        for i in 0..N {
            let mut openai = openai_costs();
            openai.total_micro_usd = i as i64;
            handle
                .send(StateMsg::Update(SourceUpdate {
                    generation: 0,
                    source: Source::OpenAiCosts,
                    result: Ok(SourcePartial::OpenAiCosts(openai)),
                }))
                .await
                .unwrap();
        }

        let snap = handle.query().await.unwrap();
        assert_eq!(
            snap.openai.as_ref().unwrap().total_micro_usd,
            (N - 1) as i64,
            "last update wins; no message was dropped"
        );
        assert_eq!(sink.snapshot_count(), N, "every update reached the sink");
    }

    #[tokio::test]
    async fn handle_clone_shares_underlying_coordinator() {
        let (handle, _join) = spawn(NullSink);
        let handle_b = handle.clone();

        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
            }))
            .await
            .unwrap();

        let snap = handle_b.query().await.unwrap();
        assert!(
            snap.claude_oauth.is_some(),
            "clone sees the same coordinator's state"
        );
    }

    #[tokio::test]
    async fn oauth_merge_populates_snapshot_pace() {
        // An OAuth update carrying a five_hour cadence must produce a non-empty
        // `pace` vec with a `five_hour` entry with plausible fractions in [0, 1].
        let (handle, _join) = spawn(NullSink);

        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeOAuth,
                result: Ok(SourcePartial::ClaudeOAuth(live_oauth_snapshot())),
            }))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert!(
            !snap.pace.is_empty(),
            "OAuth merge with cadence data must populate snap.pace"
        );
        let five = snap
            .pace
            .iter()
            .find(|wp| wp.key == "five_hour")
            .expect("five_hour entry must be present after OAuth merge");
        assert!(
            (0.0..=1.0).contains(&five.used_fraction),
            "used_fraction must be in [0, 1]; got {}",
            five.used_fraction
        );
        assert!(
            (0.0..=1.0).contains(&five.elapsed_fraction),
            "elapsed_fraction must be in [0, 1]; got {}",
            five.elapsed_fraction
        );
    }

    #[test]
    fn recompute_pace_at_advances_elapsed_fraction_from_existing_oauth() {
        let now = fixture_now();
        let reset = now + Duration::hours(3);
        let mut state = CoordinatorState {
            snapshot: Snapshot::empty(now),
            active_generation: 0,
            last_settings: None,
            jsonl_events: None,
            files_scanned: 0,
            prices: None,
        };
        state.snapshot.claude_oauth = Some(oauth_snapshot_with_reset(reset));

        recompute_pace_at(&mut state, now);
        let first_elapsed = state
            .snapshot
            .pace
            .iter()
            .find(|wp| wp.key == "five_hour")
            .expect("five_hour pace after first recompute")
            .elapsed_fraction;

        recompute_pace_at(&mut state, now + Duration::minutes(10));
        let second_elapsed = state
            .snapshot
            .pace
            .iter()
            .find(|wp| wp.key == "five_hour")
            .expect("five_hour pace after second recompute")
            .elapsed_fraction;

        assert!(
            second_elapsed > first_elapsed,
            "elapsed_fraction must advance when wall-clock time advances; \
             first={first_elapsed}, second={second_elapsed}"
        );
    }

    #[test]
    fn recompute_pace_at_prefers_fresh_statusline_without_merging_oauth() {
        let now = fixture_now();
        let mut state = test_state(now);
        let mut oauth = oauth_snapshot_with_reset(now + Duration::hours(3));
        oauth.cadences.push(anthropic_oauth::CadenceBar {
            key: "seven_day".to_string(),
            display_label: "Weekly".to_string(),
            utilization_percent: 90.0,
            resets_at: now + Duration::days(3),
        });
        state.snapshot.claude_oauth = Some(oauth);
        state.snapshot.claude_statusline = Some(statusline_payload(
            now,
            Some(vec![rate_window(
                "five_hour",
                62.0,
                now + Duration::hours(2),
            )]),
        ));

        recompute_pace_at(&mut state, now);

        assert_eq!(state.snapshot.pace.len(), 1, "sources must not be merged");
        assert_eq!(state.snapshot.pace[0].key, "five_hour");
        assert!((state.snapshot.pace[0].used_fraction - 0.62).abs() < 1e-9);
    }

    #[test]
    fn recompute_pace_at_uses_inclusive_boundary_and_falls_back_after_error() {
        let now = fixture_now();
        let captured_at = now - Duration::seconds(crate::STATUSLINE_FRESHNESS_SECS);
        let mut state = test_state(now);
        state.snapshot.claude_oauth = Some(oauth_snapshot_with_reset(now + Duration::hours(3)));
        state.snapshot.claude_statusline = Some(statusline_payload(
            captured_at,
            Some(vec![rate_window(
                "five_hour",
                62.0,
                now + Duration::hours(2),
            )]),
        ));
        recompute_pace_at(&mut state, now);
        assert!((state.snapshot.pace[0].used_fraction - 0.62).abs() < 1e-9);
        state.snapshot.claude_statusline_error = Some("reader failed".to_string());
        recompute_pace_at(&mut state, now);
        assert!((state.snapshot.pace[0].used_fraction - 0.10).abs() < 1e-9);
    }

    #[test]
    fn recompute_pace_at_falls_back_wholly_to_oauth_for_ineligible_statusline() {
        let now = fixture_now();
        let cases = [
            (
                "stale",
                now - Duration::seconds(crate::STATUSLINE_FRESHNESS_SECS + 1),
                Some(vec![rate_window(
                    "five_hour",
                    62.0,
                    now + Duration::hours(2),
                )]),
            ),
            (
                "future",
                now + Duration::seconds(1),
                Some(vec![rate_window(
                    "five_hour",
                    62.0,
                    now + Duration::hours(2),
                )]),
            ),
            ("missing rate limits", now, None),
            (
                "unknown only",
                now,
                Some(vec![rate_window("monthly", 62.0, now + Duration::days(15))]),
            ),
        ];

        for (name, captured_at, windows) in cases {
            let mut state = test_state(now);
            state.snapshot.claude_oauth = Some(oauth_snapshot_with_reset(now + Duration::hours(3)));
            state.snapshot.claude_statusline = Some(statusline_payload(captured_at, windows));

            recompute_pace_at(&mut state, now);

            if name == "unknown only" {
                assert!(
                    state.snapshot.pace.is_empty(),
                    "unknown selected windows cannot borrow OAuth pace"
                );
                continue;
            }
            assert_eq!(state.snapshot.pace.len(), 1, "{name}");
            assert_eq!(state.snapshot.pace[0].key, "five_hour", "{name}");
            assert!(
                (state.snapshot.pace[0].used_fraction - 0.10).abs() < 1e-9,
                "{name} must fall back to OAuth"
            );
        }
    }

    #[test]
    fn explicit_recompute_ages_retained_statusline_out() {
        let captured_at = fixture_now();
        let mut state = test_state(captured_at);
        state.snapshot.claude_oauth =
            Some(oauth_snapshot_with_reset(captured_at + Duration::hours(3)));
        state.snapshot.claude_statusline = Some(statusline_payload(
            captured_at,
            Some(vec![rate_window(
                "five_hour",
                62.0,
                captured_at + Duration::hours(2),
            )]),
        ));

        recompute_pace_at(&mut state, captured_at);
        assert!((state.snapshot.pace[0].used_fraction - 0.62).abs() < 1e-9);

        recompute_pace_at(
            &mut state,
            captured_at + Duration::seconds(crate::STATUSLINE_FRESHNESS_SECS + 1),
        );
        assert!(state.snapshot.pace.is_empty(), "both sources aged out");
    }

    #[test]
    fn jsonl_update_recomputes_existing_oauth_pace_before_notifying_sink() {
        let mut state = CoordinatorState {
            snapshot: Snapshot::empty(Utc::now()),
            active_generation: 0,
            last_settings: None,
            jsonl_events: None,
            files_scanned: 0,
            prices: None,
        };
        state.snapshot.claude_oauth = Some(live_oauth_snapshot_with_reset(
            Utc::now() + Duration::hours(3),
        ));
        state.snapshot.pace = vec![WindowPace {
            key: "five_hour".to_string(),
            used_fraction: 0.99,
            elapsed_fraction: 0.99,
            ratio: Some(1.0),
        }];
        let mut sink = RecordingSink::default();

        handle_msg(
            &mut state,
            &mut sink,
            StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeJsonl,
                result: Ok(SourcePartial::ClaudeJsonl(ClaudeJsonlInput {
                    events: Arc::new(sample_events()),
                    files_scanned: 3,
                })),
            }),
        );

        let snap = sink.last_snapshot().expect("JSONL update emits snapshot");
        let five = snap
            .pace
            .iter()
            .find(|wp| wp.key == "five_hour")
            .expect("five_hour pace emitted after JSONL update");
        assert!(
            (five.used_fraction - 0.10).abs() < 1e-9,
            "JSONL updates must recompute pace from cached OAuth, not emit stale pace; got {}",
            five.used_fraction
        );
    }

    #[test]
    fn refresh_recomputes_existing_oauth_pace_before_notifying_sink() {
        let mut state = CoordinatorState {
            snapshot: Snapshot::empty(Utc::now()),
            active_generation: 0,
            last_settings: None,
            jsonl_events: None,
            files_scanned: 0,
            prices: None,
        };
        state.snapshot.claude_oauth = Some(live_oauth_snapshot_with_reset(
            Utc::now() + Duration::hours(3),
        ));
        state.snapshot.pace = vec![WindowPace {
            key: "five_hour".to_string(),
            used_fraction: 0.99,
            elapsed_fraction: 0.99,
            ratio: Some(1.0),
        }];
        let mut sink = RecordingSink::default();

        handle_msg(&mut state, &mut sink, StateMsg::Refresh);

        let snap = sink.last_snapshot().expect("Refresh emits snapshot");
        let five = snap
            .pace
            .iter()
            .find(|wp| wp.key == "five_hour")
            .expect("five_hour pace emitted after refresh");
        assert!(
            (five.used_fraction - 0.10).abs() < 1e-9,
            "Refresh must recompute pace from cached OAuth, not emit stale pace; got {}",
            five.used_fraction
        );
    }

    #[test]
    fn refresh_ages_statusline_without_changing_the_source_timestamp() {
        let mut state = statusline_that_ages_out_with_oauth_fallback();
        let fetched_at = state.snapshot.fetched_at;
        let mut sink = RecordingSink::default();

        handle_msg(&mut state, &mut sink, StateMsg::Refresh);

        let snap = sink.last_snapshot().expect("Refresh emits snapshot");
        assert!(matches!(
            snap.anthropic_quota_source(),
            Some(crate::snapshot::AnthropicQuotaSource::OAuth { .. })
        ));
        assert_eq!(snap.fetched_at, fetched_at);
        assert!((snap.pace[0].used_fraction - 0.10).abs() < 1e-9);
        assert!(snap.claude_statusline_error.is_some());
    }

    #[test]
    fn refresh_ages_statusline_out_even_after_a_reader_error() {
        let mut state = statusline_that_ages_out_with_oauth_fallback();
        state.snapshot.claude_statusline_error = Some("reader failed".to_string());
        let fetched_at = state.snapshot.fetched_at;
        let mut sink = RecordingSink::default();

        handle_msg(&mut state, &mut sink, StateMsg::Refresh);

        let snap = sink.last_snapshot().expect("Refresh emits snapshot");
        assert_eq!(snap.fetched_at, fetched_at);
        assert!(matches!(
            snap.anthropic_quota_source(),
            Some(crate::snapshot::AnthropicQuotaSource::OAuth { .. })
        ));
        assert!(
            snap.claude_statusline_error
                .as_deref()
                .is_some_and(|error| error.starts_with("statusline payload is stale ("))
        );
    }

    #[test]
    fn settings_change_ages_statusline_without_changing_the_source_timestamp() {
        let mut state = statusline_that_ages_out_with_oauth_fallback();
        let fetched_at = state.snapshot.fetched_at;
        let mut sink = RecordingSink::default();
        let (applied, _confirmed) = oneshot::channel();

        handle_msg(
            &mut state,
            &mut sink,
            StateMsg::SettingsChanged {
                settings: Box::new(Settings::default()),
                generation: 1,
                applied,
            },
        );

        let snap = sink
            .last_snapshot()
            .expect("SettingsChanged emits snapshot");
        assert!(matches!(
            snap.anthropic_quota_source(),
            Some(crate::snapshot::AnthropicQuotaSource::OAuth { .. })
        ));
        assert_eq!(snap.fetched_at, fetched_at);
        assert!((snap.pace[0].used_fraction - 0.10).abs() < 1e-9);
        assert!(snap.claude_statusline_error.is_some());
    }

    #[test]
    fn unrelated_success_records_statusline_aging_before_presentation() {
        let mut state = statusline_that_ages_out_with_oauth_fallback();
        let mut sink = RecordingSink::default();

        handle_msg(
            &mut state,
            &mut sink,
            StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::OpenAiCosts,
                result: Ok(SourcePartial::OpenAiCosts(openai_costs())),
            }),
        );

        let snap = sink
            .last_snapshot()
            .expect("successful update emits snapshot");
        assert!(matches!(
            snap.anthropic_quota_source(),
            Some(crate::snapshot::AnthropicQuotaSource::OAuth { .. })
        ));
        assert!(snap.claude_statusline_error.is_some());
        assert_eq!(
            sink.last_error().map(|(source, _)| source),
            Some(Source::ClaudeStatusline)
        );
    }

    #[tokio::test]
    async fn jsonl_only_update_does_not_populate_pace() {
        // A JSONL-only update must leave `pace` empty when no OAuth cadence data
        // is available to derive from.
        let (handle, _join) = spawn(NullSink);

        handle
            .send(StateMsg::Update(SourceUpdate {
                generation: 0,
                source: Source::ClaudeJsonl,
                result: Ok(SourcePartial::ClaudeJsonl(ClaudeJsonlInput {
                    events: Arc::new(sample_events()),
                    files_scanned: 3,
                })),
            }))
            .await
            .unwrap();

        let snap = handle.query().await.unwrap();
        assert!(
            snap.pace.is_empty(),
            "a JSONL-only update must not populate pace (no OAuth cadence to derive from); \
             got {:?}",
            snap.pace
        );
    }
}
