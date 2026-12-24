//! Reads the user's local OpenAI Codex CLI session files
//! (`~/.codex/sessions/{YYYY}/{MM}/{DD}/rollout-*.jsonl`) and extracts
//! the latest rate-limit quota snapshot.
//!
//! Sits in the "data-source crate" tier alongside `claude_parser` and
//! `openai_client`. Unlike `claude_parser`, the output is a single
//! [`CodexQuotaSnapshot`] (not a stream of events) because the Codex
//! 4-quadrant matrix cell needs ONE number - the latest rate-limit
//! utilization. The parser and its fixtures define the supported wire format.
//!
//! # Public API
//!
//! - [`read_codex_quota`] - the one-stop entry point: walks the
//!   default Codex sessions directory, finds the latest session file,
//!   parses the most recent `token_count` event, returns
//!   `Option<CodexQuotaSnapshot>`.
//! - [`find_codex_sessions_dir`] / [`find_latest_session`] /
//!   [`read_latest_quota_snapshot`] - the three components if you need
//!   to plumb things differently (e.g., point at a specific session
//!   file for testing).
//!
//! # Failure modes
//!
//! Every fallible function returns `Result<_, ParseError>`. The four outcomes
//! map onto the coordinator's degraded model (AGENTS.md §3.2), which is the
//! `Snapshot::codex_quota_error` slot plus the `degraded_state` event - there
//! is no `DegradedState` enum; the coordinator boundary is string-erased. The
//! mapping lives in `watcher::tasks::safety::codex_update`: `FileMissing` and
//! `Ok(None)` are QUIET (no emit, cell reads "not configured"), while `IoError`
//! and `SchemaDrift` are loud (they set the error slot):
//!
//! - `Err(FileMissing)` - Codex CLI isn't installed (sessions
//!   directory absent). Caller treats as "Codex data not available";
//!   the Codex matrix cell shows as "not configured".
//! - `Err(IoError)` - filesystem error (permission denied, disk
//!   failure) on a directory or file that DID exist. Loud signal;
//!   caller surfaces an error state rather than silently degrading.
//! - `Err(SchemaDrift)` - file(s) contained `token_count` event(s)
//!   but every one of them had unexpected shape. Codex CLI likely
//!   shipped a breaking schema change. Caller surfaces "Codex data
//!   temporarily unavailable" + the path/line in the error so the
//!   maintainer knows where to start debugging.
//! - `Ok(None)` - everything I/O worked, but the latest session had
//!   zero parseable `token_count` events (e.g. session crashed before
//!   quota accounting fired). NOT a drift signal; just no data yet.
//! - `Ok(Some(snap))` - the happy path.
//!
//! # `CODEX_CONFIG_DIR`
//!
//! The env var `CODEX_CONFIG_DIR` overrides the default home-dir
//! resolution and is appended with `sessions/` (matches Codex CLI's
//! `$CODEX_HOME` semantic).

pub mod errors;
pub mod parser;
pub mod types;
pub mod walker;

pub use errors::ParseError;
pub use parser::read_latest_quota_snapshot;
pub use types::{
    CodexCredits, CodexQuotaSnapshot, CodexTokenUsage, RateLimitWindow,
    WINDOW_DURATION_TOLERANCE_MINUTES, WindowKind,
};
pub use walker::{
    CODEX_CONFIG_DIR_ENV, collect_sessions_newest_first, collect_sessions_newest_first_until,
    find_codex_sessions_dir, find_latest_session,
};

/// After the newest rollout proves empty, inspect only a bounded number of
/// older files. A corrupt or freshly-created session should not turn every
/// statusline prompt into an all-history JSONL parse.
const MAX_FALLBACK_SESSION_FILES: usize = 32;

/// One-stop convenience: resolve the Codex sessions directory, walk rollout
/// files newest-first, parse the newest plus at most 32 fallback files until one
/// yields a `token_count` snapshot, return it.
///
/// Returns `Ok(None)` if Codex is installed but the bounded candidate set lacks
/// a parseable `token_count` event (or no rollout files exist at all).
/// Returns `Err(FileMissing)` if Codex isn't installed at all. Surfaces the
/// first `SchemaDrift` / `IoError` from the newest file that hit it, instead
/// of silently masking a drift signal behind older data.
///
/// Walking older sessions matters at day-rollover and after fresh `codex`
/// invocations: a brand-new session file exists but hasn't logged a
/// `token_count` yet, while yesterday's session still carries valid 7-day
/// quota state.
pub fn read_codex_quota() -> Result<Option<CodexQuotaSnapshot>, ParseError> {
    let dir = find_codex_sessions_dir()?;
    read_codex_quota_from_dir(&dir)
}

/// Prompt-path variant of [`read_codex_quota`] that cooperatively stops both
/// rollout discovery and fallback parsing at `deadline`.
pub fn read_codex_quota_until(
    deadline: std::time::Instant,
) -> Result<Option<CodexQuotaSnapshot>, ParseError> {
    let dir = find_codex_sessions_dir()?;
    let sessions = collect_sessions_newest_first_until(&dir, deadline)?;
    for path in sessions
        .into_iter()
        .take(MAX_FALLBACK_SESSION_FILES.saturating_add(1))
    {
        if std::time::Instant::now() >= deadline {
            return Ok(None);
        }
        if let Some(snapshot) = read_latest_quota_snapshot(&path)? {
            return Ok(Some(snapshot));
        }
    }
    Ok(None)
}

fn read_codex_quota_from_dir(
    dir: &std::path::Path,
) -> Result<Option<CodexQuotaSnapshot>, ParseError> {
    let already_probed = match try_latest_quota_snapshot(dir)? {
        LatestQuotaProbe::HasSnapshot { snapshot, .. } => return Ok(Some(snapshot)),
        LatestQuotaProbe::NoSessions => return Ok(None),
        LatestQuotaProbe::NoSnapshotInLatest(path) => path,
    };
    let sessions = collect_sessions_newest_first(dir)?;
    for path in sessions
        .into_iter()
        .filter(|path| path != &already_probed)
        .take(MAX_FALLBACK_SESSION_FILES)
    {
        // ? propagates SchemaDrift / IoError immediately so a Codex schema
        // change isn't hidden behind older sessions. Ok(None) ("session has
        // no token_count yet") falls through to the next-older candidate.
        if let Some(snap) = read_latest_quota_snapshot(&path)? {
            return Ok(Some(snap));
        }
    }
    Ok(None)
}

#[derive(Debug, PartialEq)]
enum LatestQuotaProbe {
    HasSnapshot {
        path: std::path::PathBuf,
        snapshot: CodexQuotaSnapshot,
    },
    NoSnapshotInLatest(std::path::PathBuf),
    NoSessions,
}

fn try_latest_quota_snapshot(dir: &std::path::Path) -> Result<LatestQuotaProbe, ParseError> {
    let Some(path) = find_latest_session(dir)? else {
        return Ok(LatestQuotaProbe::NoSessions);
    };
    match read_latest_quota_snapshot(&path)? {
        Some(snapshot) => Ok(LatestQuotaProbe::HasSnapshot { path, snapshot }),
        None => Ok(LatestQuotaProbe::NoSnapshotInLatest(path)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, SystemTime};
    use tempfile::TempDir;

    const SESSION_META: &str = r#"{"timestamp":"2026-05-14T06:20:00Z","type":"session_meta","payload":{"id":"session-fast-path","cwd":"/tmp/project"}}"#;
    const TOKEN_COUNT_3PCT: &str = r#"{"timestamp":"2026-05-14T06:23:25.393Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":29331}},"rate_limits":{"limit_id":"codex","limit_name":null,"primary":{"used_percent":3.0,"window_minutes":10080,"resets_at":1779344602},"secondary":null,"credits":null,"plan_type":"go","rate_limit_reached_type":null}}}"#;
    const TOKEN_COUNT_5PCT: &str = r#"{"timestamp":"2026-05-14T07:05:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{},"rate_limits":{"limit_id":"codex","primary":{"used_percent":5.0,"window_minutes":10080,"resets_at":1779344607},"secondary":null,"plan_type":"go","rate_limit_reached_type":null}}}"#;

    fn touch_jsonl(path: &Path, content: impl AsRef<[u8]>, mtime_offset_secs: i64) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
        let now = SystemTime::now();
        let target = if mtime_offset_secs >= 0 {
            now + Duration::from_secs(mtime_offset_secs as u64)
        } else {
            now - Duration::from_secs((-mtime_offset_secs) as u64)
        };
        let f = fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(target).unwrap();
    }

    #[test]
    fn latest_quota_snapshot_shortcut_reads_newest_session() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        touch_jsonl(
            &root.join("2026/05/14/rollout-older.jsonl"),
            format!("{SESSION_META}\n{TOKEN_COUNT_3PCT}\n"),
            -3600,
        );
        touch_jsonl(
            &root.join("2026/05/15/rollout-newer.jsonl"),
            format!("{SESSION_META}\n{TOKEN_COUNT_5PCT}\n"),
            -60,
        );

        match try_latest_quota_snapshot(root).expect("latest shortcut succeeds") {
            LatestQuotaProbe::HasSnapshot { snapshot, .. } => {
                assert_eq!(snapshot.primary.used_percent, 5.0);
            }
            other => panic!("expected latest quota snapshot, got {other:?}"),
        }
    }

    #[test]
    fn latest_quota_snapshot_shortcut_reports_probe_path_when_empty() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let newest = root.join("2026/05/15/rollout-newer.jsonl");
        touch_jsonl(&newest, SESSION_META, -60);

        assert_eq!(
            try_latest_quota_snapshot(root).expect("latest shortcut succeeds"),
            LatestQuotaProbe::NoSnapshotInLatest(newest)
        );
    }

    #[test]
    fn invalid_bytes_around_quota_do_not_hide_the_reading() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("rollout.jsonl");
        let bytes = [
            b"\xff\n".as_slice(),
            TOKEN_COUNT_5PCT.as_bytes(),
            b"\n\xfe\n",
        ]
        .concat();
        fs::write(&path, bytes).unwrap();
        let snapshot = read_latest_quota_snapshot(&path).unwrap().unwrap();
        assert_eq!(snapshot.primary.used_percent, 5.0);
    }

    #[test]
    fn unreadable_records_in_newest_rollout_allow_fallback() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        touch_jsonl(&root.join("rollout-older.jsonl"), TOKEN_COUNT_3PCT, -3600);
        touch_jsonl(&root.join("rollout-newer.jsonl"), b"\xff\n\xfe\n", -60);
        let snapshot = read_codex_quota_from_dir(root).unwrap().unwrap();
        assert_eq!(snapshot.primary.used_percent, 3.0);
    }

    #[test]
    fn fallback_does_not_parse_unbounded_old_session_history() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        touch_jsonl(
            &root.join("rollout-valid-but-too-old.jsonl"),
            format!("{SESSION_META}\n{TOKEN_COUNT_3PCT}\n"),
            -10_000,
        );
        for index in 0..=MAX_FALLBACK_SESSION_FILES {
            touch_jsonl(
                &root.join(format!("rollout-empty-{index:02}.jsonl")),
                SESSION_META,
                -(index as i64),
            );
        }

        assert!(
            read_codex_quota_from_dir(root).unwrap().is_none(),
            "a snapshot beyond the bounded fallback must not be parsed"
        );
    }
}
