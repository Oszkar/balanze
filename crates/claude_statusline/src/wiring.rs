//! Owns the `statusLine` stanza in Claude Code's `settings.json`.
//!
//! This module is the only code that reads or writes the `statusLine` key in
//! Claude's `settings.json`. That is the same ownership-boundary pattern used
//! by `anthropic_oauth`, which is the only reader of Claude's OAuth credential.
//!
//! Search order (first existing path wins):
//!   1. `$XDG_CONFIG_HOME/claude/settings.json` (if XDG_CONFIG_HOME is set)
//!   2. `~/.claude/settings.json` - legacy, still used on Windows + many macOS installs
//!   3. `~/.config/claude/settings.json` - Claude Code v1.0.30+ on some platforms
//!
//! All writes in this module use atomic tmp+rename, preserve all other keys,
//! and create the file and parent directory if absent (AGENTS.md §3.4 pattern:
//! no secret, so no 0o600 requirement; plain ACL inheritance is fine).

use std::path::{Path, PathBuf};

use crate::errors::StatuslineError;

/// Canonical `statusLine.command` Balanze wires into Claude Code's
/// `settings.json`. Bare `balanze-cli` assumes it is on PATH (true after
/// `cargo install`). Shared by the CLI `setup` flow and the desktop Settings UI
/// so the two can't drift.
pub const STATUSLINE_INVOCATION: &str = "balanze-cli statusline";

/// Whether the `statusLine` stanza is owned by Balanze, absent, or taken by
/// something else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireStatus {
    /// No `settings.json` exists, or the file has no `statusLine` key.
    Unwired,
    /// `statusLine.command` is exactly [`STATUSLINE_INVOCATION`].
    WiredToBalanze,
    /// A supported stanza runs another command.
    OccupiedBy(String),
}

/// Return the first existing settings path, or `SettingsMissing` listing every
/// path searched.
pub fn locate_settings_path() -> Result<PathBuf, StatuslineError> {
    locate_candidates(candidate_paths())
}

fn locate_candidates(candidates: Vec<PathBuf>) -> Result<PathBuf, StatuslineError> {
    for path in &candidates {
        match std::fs::symlink_metadata(path) {
            Ok(_) => {
                resolve_settings_target(path)?;
                return Ok(path.clone());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(source) => {
                return Err(StatuslineError::SettingsIo {
                    path: path.clone(),
                    source,
                });
            }
        }
    }
    // candidate_paths() is empty only when no home/XDG var is set - unreachable on a normal desktop; mirrors anthropic_oauth::locate_credentials.
    Err(StatuslineError::SettingsMissing {
        searched: candidates,
    })
}

/// Select the create location only when every candidate is absent.
pub fn settings_path_or_default() -> Result<PathBuf, StatuslineError> {
    match locate_settings_path() {
        Err(StatuslineError::SettingsMissing { .. }) => Ok(default_settings_path()),
        result => result,
    }
}

/// The canonical create location when no `settings.json` exists yet:
/// `~/.claude/settings.json` (USERPROFILE/HOME-based, like `credentials.rs`
/// `home_dir()`).
pub fn default_settings_path() -> PathBuf {
    home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude")
        .join("settings.json")
}

fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        out.push(PathBuf::from(xdg).join("claude").join("settings.json"));
    }
    if let Some(home) = home_dir() {
        out.push(home.join(".claude").join("settings.json"));
        out.push(home.join(".config").join("claude").join("settings.json"));
    }
    out
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// A single read supplies the ownership decision, the editable document,
/// and the exact bytes expected at publication. None records an absent file.
pub(super) struct ClaudeSettings {
    pub(super) path: PathBuf,
    original: Option<Vec<u8>>,
    root: serde_json::Map<String, serde_json::Value>,
}

fn read_existing(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A dangling link installed during this operation is not a free slot.
            match std::fs::symlink_metadata(path) {
                Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => Ok(None),
                _ => Err(e),
            }
        }
        Err(e) => Err(e),
    }
}

impl ClaudeSettings {
    pub(super) fn read(path: &Path) -> Result<Self, StatuslineError> {
        let supplied = path;
        let path = resolve_settings_target(path)?;
        let original = read_existing(&path).map_err(|source| StatuslineError::SettingsIo {
            path: path.clone(),
            source,
        })?;
        let root = match &original {
            None => serde_json::Map::new(),
            Some(bytes) => {
                serde_json::from_slice(bytes).map_err(|e| StatuslineError::SettingsMalformed {
                    path: supplied.to_owned(),
                    reason: e.to_string(),
                })?
            }
        };
        Ok(Self {
            path,
            original,
            root,
        })
    }

    pub(super) fn status(&self) -> Result<WireStatus, StatuslineError> {
        let Some(stanza) = self.root.get("statusLine") else {
            return Ok(WireStatus::Unwired);
        };
        let unsupported = || StatuslineError::UnsupportedStanza {
            path: self.path.clone(),
        };
        if stanza.get("type").is_some_and(|kind| kind != "command") {
            return Err(unsupported());
        }
        match stanza
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(unsupported)?
        {
            STATUSLINE_INVOCATION => Ok(WireStatus::WiredToBalanze),
            command => Ok(WireStatus::OccupiedBy(command.to_owned())),
        }
    }

    pub(super) fn set_command(mut self, command: &str) -> Result<(), StatuslineError> {
        self.root
            .entry("statusLine")
            .or_insert_with(|| serde_json::json!({"type": "command"}))["command"] = command.into();
        self.publish()
    }

    fn remove_command(mut self) -> Result<(), StatuslineError> {
        self.root.remove("statusLine");
        self.publish()
    }

    fn publish(&self) -> Result<(), StatuslineError> {
        let path = &self.path;
        let io_error = |source| StatuslineError::SettingsIo {
            path: path.clone(),
            source,
        };
        let serialized = serde_json::to_vec_pretty(&self.root).map_err(|e| {
            StatuslineError::SettingsMalformed {
                path: path.clone(),
                reason: e.to_string(),
            }
        })?;
        std::fs::create_dir_all(atomic_file::resolve_parent(path)).map_err(io_error)?;
        atomic_file::atomic_write_checked(path, &serialized, atomic_file::Permissions::Default, |target| {
            if (self.original.is_some() && target != path) || target.is_symlink() || read_existing(target)? != self.original {
                return Err(std::io::Error::other("Claude settings changed during the operation. Retry using the current settings."));
            }
            Ok(())
        }).map_err(io_error)
    }
}

pub fn read_wire_status(path: &Path) -> Result<WireStatus, StatuslineError> {
    ClaudeSettings::read(path)?.status()
}

/// Wire only a free slot or the same command. Explicit replacement owns backup.
pub fn wire_statusline(path: &Path, invocation: &str) -> Result<(), StatuslineError> {
    wire_document(ClaudeSettings::read(path)?, invocation)
}

fn wire_document(document: ClaudeSettings, invocation: &str) -> Result<(), StatuslineError> {
    match document.status()? {
        WireStatus::Unwired => document.set_command(invocation),
        WireStatus::WiredToBalanze if invocation == STATUSLINE_INVOCATION => Ok(()),
        WireStatus::OccupiedBy(current) if current == invocation => Ok(()),
        _ => Err(StatuslineError::Occupied),
    }
}

/// Restore into a free or Balanze-owned slot, or remove Balanze's own stanza.
pub fn restore_statusline(path: &Path, previous: Option<&str>) -> Result<bool, StatuslineError> {
    restore_document(ClaudeSettings::read(path)?, previous)
}

pub(super) fn restore_document(
    document: ClaudeSettings,
    previous: Option<&str>,
) -> Result<bool, StatuslineError> {
    match (document.status()?, previous) {
        (WireStatus::OccupiedBy(_), _) | (WireStatus::Unwired, None) => Ok(false),
        (_, Some(command)) => document.set_command(command).map(|()| true),
        (WireStatus::WiredToBalanze, None) => document.remove_command().map(|()| true),
    }
}

pub fn unwire_statusline(path: &Path) -> Result<(), StatuslineError> {
    restore_statusline(path, None).map(|_| ())
}

fn resolve_settings_target(path: &Path) -> Result<PathBuf, StatuslineError> {
    atomic_file::resolve_write_target(path).map_err(|source| StatuslineError::SettingsIo {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVOCATION: &str = "balanze-cli statusline";

    fn write_settings(path: &Path, content: &str) {
        std::fs::write(path, content.as_bytes()).unwrap();
    }

    #[cfg(unix)]
    fn create_symlink_or_skip(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).unwrap();
        true
    }

    #[cfg(windows)]
    fn create_symlink_or_skip(target: &Path, link: &Path) -> bool {
        match std::os::windows::fs::symlink_file(target, link) {
            Ok(()) => true,
            Err(error) if windows_symlink_privilege_missing(&error) => {
                eprintln!("skipping symlink test: Windows symlink privilege is unavailable");
                false
            }
            Err(error) => panic!("failed to create symlink fixture: {error}"),
        }
    }

    #[cfg(windows)]
    fn windows_symlink_privilege_missing(error: &std::io::Error) -> bool {
        const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;
        error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD)
    }

    #[cfg(windows)]
    #[test]
    fn only_missing_windows_symlink_privilege_is_skippable() {
        assert!(windows_symlink_privilege_missing(
            &std::io::Error::from_raw_os_error(1314)
        ));
        assert!(!windows_symlink_privilege_missing(
            &std::io::Error::from_raw_os_error(5)
        ));
    }

    // ── read_wire_status ────────────────────────────────────────────────────

    #[test]
    fn wire_and_restore_detect_intervening_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for restore in [false, true] {
            for competing_command in [false, true] {
                let mut root = serde_json::json!({"theme":"dark"});
                if restore {
                    root["statusLine"] = serde_json::json!({"type":"command","command":INVOCATION});
                }
                write_settings(&path, &root.to_string());
                let document = ClaudeSettings::read(&path).unwrap();
                if competing_command {
                    root["statusLine"] =
                        serde_json::json!({"type":"command","command":"someone-else"});
                } else {
                    root["theme"] = "light".into();
                }
                let edit = root.to_string();
                write_settings(&path, &edit);
                let result = if restore {
                    restore_document(document, Some("saved")).map(|_| ())
                } else {
                    wire_document(document, INVOCATION)
                };
                assert!(result.unwrap_err().to_string().contains("Retry"));
                assert_eq!(std::fs::read_to_string(&path).unwrap(), edit);
            }
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn dangling_first_candidate_blocks_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.json");
        let second = dir.path().join("second.json");
        write_settings(&second, "{}");
        if create_symlink_or_skip(&dir.path().join("missing"), &first) {
            assert!(
                matches!(locate_candidates(vec![first.clone(), second]), Err(StatuslineError::SettingsIo {path, ..}) if path == first)
            );
        }
    }

    #[test]
    fn read_wire_status_missing_file_is_unwired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        // File does not exist.
        assert_eq!(read_wire_status(&path).unwrap(), WireStatus::Unwired);
    }

    #[test]
    fn read_wire_status_no_statusline_key_is_unwired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(&path, r#"{"theme":"dark"}"#);
        assert_eq!(read_wire_status(&path).unwrap(), WireStatus::Unwired);
    }

    #[test]
    fn read_wire_status_wired_to_balanze() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(
            &path,
            r#"{"statusLine":{"type":"command","command":"balanze-cli statusline"}}"#,
        );
        assert_eq!(read_wire_status(&path).unwrap(), WireStatus::WiredToBalanze);
    }

    #[test]
    fn read_wire_status_foreign_wrapper_is_occupied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let command = "foreign-wrapper balanze-cli statusline";
        write_settings(
            &path,
            &format!(r#"{{"statusLine":{{"type":"command","command":"{command}"}}}}"#),
        );

        assert_eq!(
            read_wire_status(&path).unwrap(),
            WireStatus::OccupiedBy(command.to_string())
        );
        assert!(
            !restore_statusline(&path, None).unwrap(),
            "a foreign wrapper must never be removed"
        );
        assert_eq!(
            read_wire_status(&path).unwrap(),
            WireStatus::OccupiedBy(command.to_string())
        );
    }

    #[test]
    fn read_wire_status_composed_command_is_occupied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let command = "balanze-cli statusline | foreign-filter";
        write_settings(
            &path,
            &format!(r#"{{"statusLine":{{"type":"command","command":"{command}"}}}}"#),
        );

        assert_eq!(
            read_wire_status(&path).unwrap(),
            WireStatus::OccupiedBy(command.to_string())
        );
    }

    #[test]
    fn read_wire_status_detects_occupied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(
            &path,
            r#"{"statusLine":{"type":"command","command":"other-tool --status"}}"#,
        );
        match read_wire_status(&path).unwrap() {
            WireStatus::OccupiedBy(cmd) => assert_eq!(cmd, "other-tool --status"),
            other => panic!("expected OccupiedBy, got {other:?}"),
        }
    }

    #[test]
    fn unfamiliar_stanzas_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for stanza in [
            r#"{"type":"command","command":42}"#,
            r#"{"type":"command"}"#,
            r#"{"type":"other","command":"balanze-cli statusline"}"#,
            "null",
        ] {
            let input = format!(r#"{{"statusLine":{stanza}}}"#);
            write_settings(&path, &input);
            assert!(matches!(
                read_wire_status(&path),
                Err(StatuslineError::UnsupportedStanza { .. })
            ));
            assert!(wire_statusline(&path, INVOCATION).is_err());
            assert!(restore_statusline(&path, None).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), input);
        }
    }

    #[test]
    fn malformed_settings_is_settings_malformed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(&path, "{not valid json");
        match read_wire_status(&path) {
            Err(StatuslineError::SettingsMalformed { path: p, reason }) => {
                assert_eq!(p, path);
                assert!(!reason.is_empty());
            }
            other => panic!("expected SettingsMalformed, got {other:?}"),
        }
    }

    #[test]
    fn read_wire_status_root_not_object_is_settings_malformed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(&path, "[1,2,3]");
        match read_wire_status(&path) {
            Err(StatuslineError::SettingsMalformed { .. }) => {}
            other => panic!("expected SettingsMalformed, got {other:?}"),
        }
    }

    // ── wire_statusline ──────────────────────────────────────────────────────

    #[test]
    fn wire_preserves_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(&path, r#"{"theme":"dark","someOtherTool":{"active":true}}"#);

        wire_statusline(&path, INVOCATION).unwrap();

        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["someOtherTool"]["active"], true);
        assert_eq!(v["statusLine"]["command"], INVOCATION);
        assert_eq!(v["statusLine"]["type"], "command");
    }

    #[test]
    fn wire_preserves_existing_object_key_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(
            &path,
            r#"{"zLastAlphabetically":1,"aFirstAlphabetically":2}"#,
        );

        wire_statusline(&path, INVOCATION).unwrap();

        let written = std::fs::read_to_string(&path).unwrap();
        let z = written.find("zLastAlphabetically").unwrap();
        let a = written.find("aFirstAlphabetically").unwrap();
        let statusline = written.find("statusLine").unwrap();
        assert!(
            z < a && a < statusline,
            "existing keys must retain insertion order and statusLine must be appended: {written}"
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn resolved_transaction_cannot_be_redirected_by_retargeting_the_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.json");
        let second = dir.path().join("second.json");
        let link = dir.path().join("settings.json");
        write_settings(&first, r#"{"owner":"first"}"#);
        write_settings(&second, r#"{"owner":"second"}"#);
        if !create_symlink_or_skip(&first, &link) {
            return;
        }

        let resolved = resolve_settings_target(&link).unwrap();
        std::fs::remove_file(&link).unwrap();
        if !create_symlink_or_skip(&second, &link) {
            return;
        }
        wire_statusline(&resolved, INVOCATION).unwrap();

        let first_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&first).unwrap()).unwrap();
        let second_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&second).unwrap()).unwrap();
        assert_eq!(first_json["owner"], "first");
        assert_eq!(first_json["statusLine"]["command"], INVOCATION);
        assert_eq!(second_json, serde_json::json!({"owner": "second"}));
    }

    #[test]
    fn wire_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        wire_statusline(&path, INVOCATION).unwrap();
        assert_eq!(read_wire_status(&path).unwrap(), WireStatus::WiredToBalanze);

        // Wire again - must still be WiredToBalanze and content must be stable.
        wire_statusline(&path, INVOCATION).unwrap();
        assert_eq!(read_wire_status(&path).unwrap(), WireStatus::WiredToBalanze);

        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["statusLine"]["command"], INVOCATION);
    }

    #[test]
    fn default_path_or_missing_creates_minimal() {
        // Wire into a non-existent path under a tempdir - parent dir also absent.
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("subdir").join("settings.json");

        wire_statusline(&path, INVOCATION).unwrap();

        assert!(path.exists(), "file must be created");
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["statusLine"]["command"], INVOCATION);
        assert_eq!(v["statusLine"]["type"], "command");
        // Only the statusLine key - nothing else.
        assert_eq!(
            v.as_object().unwrap().len(),
            1,
            "minimal file must have exactly one key"
        );
    }

    #[test]
    fn no_tmp_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(&path, r#"{"a":1}"#);

        wire_statusline(&path, INVOCATION).unwrap();

        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "tmp files must be cleaned up: {leftovers:?}"
        );
    }

    #[test]
    fn wire_refuses_existing_statusline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(
            &path,
            r#"{"statusLine":{"type":"command","command":"old-tool"}}"#,
        );

        assert!(matches!(
            wire_statusline(&path, INVOCATION),
            Err(StatuslineError::Occupied)
        ));

        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["statusLine"]["command"], "old-tool");
    }

    #[test]
    fn wire_malformed_existing_file_is_settings_malformed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(&path, "{not valid json");

        match wire_statusline(&path, INVOCATION) {
            Err(StatuslineError::SettingsMalformed { .. }) => {}
            other => panic!("expected SettingsMalformed, got {other:?}"),
        }
    }

    // ── unwire_statusline ─────────────────────────────────────────────────────

    #[test]
    fn unwire_removes_stanza_preserving_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(
            &path,
            r#"{"theme":"dark","statusLine":{"type":"command","command":"balanze-cli statusline"}}"#,
        );

        unwire_statusline(&path).unwrap();

        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["theme"], "dark");
        assert!(v.get("statusLine").is_none(), "statusLine should be gone");
        assert_eq!(read_wire_status(&path).unwrap(), WireStatus::Unwired);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn resolved_unwire_cannot_be_redirected_by_retargeting_the_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.json");
        let second = dir.path().join("second.json");
        let link = dir.path().join("settings.json");
        write_settings(
            &first,
            r#"{"owner":"first","statusLine":{"type":"command","command":"balanze-cli statusline"}}"#,
        );
        write_settings(
            &second,
            r#"{"owner":"second","statusLine":{"type":"command","command":"other-tool"}}"#,
        );
        if !create_symlink_or_skip(&first, &link) {
            return;
        }

        let resolved = resolve_settings_target(&link).unwrap();
        std::fs::remove_file(&link).unwrap();
        if !create_symlink_or_skip(&second, &link) {
            return;
        }
        unwire_statusline(&resolved).unwrap();

        let first_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&first).unwrap()).unwrap();
        let second_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&second).unwrap()).unwrap();
        assert_eq!(first_json, serde_json::json!({"owner": "first"}));
        assert_eq!(second_json["owner"], "second");
        assert_eq!(second_json["statusLine"]["command"], "other-tool");
    }

    #[test]
    fn unwire_missing_file_is_noop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        unwire_statusline(&path).unwrap();
        assert!(!path.exists(), "must not create the file");
    }

    #[test]
    fn unwire_absent_key_is_noop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(&path, r#"{"theme":"dark"}"#);
        unwire_statusline(&path).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["theme"], "dark");
    }

    #[test]
    fn wire_then_unwire_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_settings(&path, r#"{"keep":true}"#);

        wire_statusline(&path, INVOCATION).unwrap();
        assert_eq!(read_wire_status(&path).unwrap(), WireStatus::WiredToBalanze);

        unwire_statusline(&path).unwrap();
        assert_eq!(read_wire_status(&path).unwrap(), WireStatus::Unwired);
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["keep"], true, "unrelated keys survive the roundtrip");
    }

    // ── restore_statusline ────────────────────────────────────────────────────

    #[test]
    fn restore_writes_previous_command() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        wire_statusline(&path, INVOCATION).unwrap(); // Balanze is wired
        assert!(
            restore_statusline(&path, Some("cship prompt")).unwrap(),
            "wrote the restored command"
        );
        assert_eq!(
            read_wire_status(&path).unwrap(),
            WireStatus::OccupiedBy("cship prompt".to_string())
        );
    }

    #[test]
    fn restore_none_unwires() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        wire_statusline(&path, INVOCATION).unwrap();
        assert!(restore_statusline(&path, None).unwrap(), "wrote (unwired)");
        assert_eq!(read_wire_status(&path).unwrap(), WireStatus::Unwired);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn resolved_restore_command_cannot_be_redirected_by_retargeting_the_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.json");
        let second = dir.path().join("second.json");
        let link = dir.path().join("settings.json");
        write_settings(
            &first,
            r#"{"statusLine":{"type":"command","command":"balanze-cli statusline"}}"#,
        );
        write_settings(
            &second,
            r#"{"statusLine":{"type":"command","command":"other-tool"}}"#,
        );
        if !create_symlink_or_skip(&first, &link) {
            return;
        }

        let resolved = resolve_settings_target(&link).unwrap();
        std::fs::remove_file(&link).unwrap();
        if !create_symlink_or_skip(&second, &link) {
            return;
        }
        assert!(restore_statusline(&resolved, Some("saved-tool")).unwrap());

        assert_eq!(
            read_wire_status(&first).unwrap(),
            WireStatus::OccupiedBy("saved-tool".to_string())
        );
        assert_eq!(
            read_wire_status(&second).unwrap(),
            WireStatus::OccupiedBy("other-tool".to_string())
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn resolved_restore_none_cannot_be_redirected_by_retargeting_the_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.json");
        let second = dir.path().join("second.json");
        let link = dir.path().join("settings.json");
        write_settings(
            &first,
            r#"{"statusLine":{"type":"command","command":"balanze-cli statusline"}}"#,
        );
        write_settings(
            &second,
            r#"{"statusLine":{"type":"command","command":"other-tool"}}"#,
        );
        if !create_symlink_or_skip(&first, &link) {
            return;
        }

        let resolved = resolve_settings_target(&link).unwrap();
        std::fs::remove_file(&link).unwrap();
        if !create_symlink_or_skip(&second, &link) {
            return;
        }
        assert!(restore_statusline(&resolved, None).unwrap());

        assert_eq!(read_wire_status(&first).unwrap(), WireStatus::Unwired);
        assert_eq!(
            read_wire_status(&second).unwrap(),
            WireStatus::OccupiedBy("other-tool".to_string())
        );
    }

    #[test]
    fn restore_none_leaves_foreign_command_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        // A foreign tool owns the statusLine and Balanze never displaced it.
        wire_statusline(&path, "cship prompt").unwrap();
        // No backup + not Balanze-wired -> the foreign command must be left intact.
        assert!(!restore_statusline(&path, None).unwrap(), "did not write");
        assert_eq!(
            read_wire_status(&path).unwrap(),
            WireStatus::OccupiedBy("cship prompt".to_string())
        );
    }

    #[test]
    fn restore_some_leaves_foreign_command_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        // A different foreign tool now owns the statusLine (e.g. the user re-set
        // it after a Balanze replace). Restoring the backup must NOT clobber it.
        wire_statusline(&path, "other-tool prompt").unwrap();
        assert!(
            !restore_statusline(&path, Some("cship prompt")).unwrap(),
            "did not write over a foreign command"
        );
        assert_eq!(
            read_wire_status(&path).unwrap(),
            WireStatus::OccupiedBy("other-tool prompt".to_string())
        );
    }
}
