//! Coordinates Balanze's statusline backup with Claude Code's settings file.
//!
//! The two files cannot be committed atomically. This module therefore owns the
//! safe ordering: persist a displaced command before wiring Claude, roll that
//! backup back only when a failed write leaves the original command installed,
//! and retain it when publication is uncertain. Clear it after restore succeeds.
//! The Balanze settings lock stays held across the full workflow so
//! two cooperating Balanze processes cannot interleave these steps.

use std::path::Path;

use thiserror::Error;

use crate::wiring::{ClaudeSettings, restore_document};
use crate::{StatuslineError, WireStatus, read_wire_status};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplaceOutcome {
    Wired,
    Replaced { displaced: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    Restored(String),
    AlreadyRestored(String),
    Unwired,
    NothingToDo,
    Refused { occupying_command: String },
}

#[derive(Debug, Error)]
pub enum StatuslineWorkflowError {
    #[error(transparent)]
    Settings(#[from] settings::SettingsError),

    #[error(transparent)]
    Statusline(#[from] StatuslineError),

    #[error(
        "Claude statusLine write failed ({write}); restoring the prior Balanze backup also failed ({rollback})"
    )]
    Rollback {
        write: StatuslineError,
        rollback: settings::SettingsError,
    },
}

pub fn replace_statusline_with_backup(
    claude_settings_path: &Path,
    invocation: &str,
) -> Result<ReplaceOutcome, StatuslineWorkflowError> {
    let balanze_settings_path = settings::default_path()?;
    replace_statusline_with_backup_at(
        &balanze_settings_path,
        claude_settings_path,
        invocation,
        ClaudeSettings::set_command,
        |transaction| transaction.publish(),
    )
}

fn replace_statusline_with_backup_at(
    balanze_settings_path: &Path,
    claude_settings_path: &Path,
    invocation: &str,
    write_claude: impl FnOnce(ClaudeSettings, &str) -> Result<(), StatuslineError>,
    rollback_balanze: impl FnOnce(&settings::SettingsTransaction) -> Result<(), settings::SettingsError>,
) -> Result<ReplaceOutcome, StatuslineWorkflowError> {
    let mut transaction = settings::begin_update_at(balanze_settings_path)?;
    let prior_backup = transaction.settings().statusline.replaced_command.clone();
    let document = ClaudeSettings::read(claude_settings_path)?;
    let status = document.status()?;

    let displaced = match &status {
        WireStatus::OccupiedBy(command) => {
            transaction.settings_mut().statusline.replaced_command = Some(command.clone());
            transaction.publish()?;
            Some(command.clone())
        }
        _ => None,
    };

    let target = document.path.clone();
    if let Err(write) = write_claude(document, invocation) {
        // Atomic publication can return an error after rename (parent fsync).
        // Only discard the new backup when a reread proves the displaced
        // command is still installed. An unreadable or changed file leaves
        // publication uncertain, so keeping the backup is the safe outcome.
        if displaced.as_ref().is_some_and(|command| {
            matches!(read_wire_status(&target), Ok(WireStatus::OccupiedBy(current)) if current == *command)
        }) {
            transaction.settings_mut().statusline.replaced_command = prior_backup;
            if let Err(rollback) = rollback_balanze(&transaction) {
                return Err(StatuslineWorkflowError::Rollback { write, rollback });
            }
        }
        return Err(StatuslineWorkflowError::Statusline(write));
    }

    Ok(match displaced {
        Some(displaced) => ReplaceOutcome::Replaced { displaced },
        None => ReplaceOutcome::Wired,
    })
}

pub fn restore_statusline_from_backup(
    claude_settings_path: &Path,
) -> Result<RestoreOutcome, StatuslineWorkflowError> {
    let balanze_settings_path = settings::default_path()?;
    restore_statusline_from_backup_at(&balanze_settings_path, claude_settings_path)
}

fn restore_statusline_from_backup_at(
    balanze_settings_path: &Path,
    claude_settings_path: &Path,
) -> Result<RestoreOutcome, StatuslineWorkflowError> {
    let mut transaction = settings::begin_update_at(balanze_settings_path)?;
    let previous = transaction.settings().statusline.replaced_command.clone();
    let document = ClaudeSettings::read(claude_settings_path)?;
    let status = document.status()?;

    if let Some(previous) = previous {
        if let WireStatus::OccupiedBy(current) = &status {
            if current == &previous {
                transaction.settings_mut().statusline.replaced_command = None;
                transaction.publish()?;
                return Ok(RestoreOutcome::AlreadyRestored(previous));
            }
            return Ok(RestoreOutcome::Refused {
                occupying_command: current.clone(),
            });
        }

        restore_document(document, Some(&previous))?;
        transaction.settings_mut().statusline.replaced_command = None;
        transaction.publish()?;
        return Ok(RestoreOutcome::Restored(previous));
    }

    match status {
        WireStatus::WiredToBalanze => {
            if restore_document(document, None)? {
                Ok(RestoreOutcome::Unwired)
            } else {
                Ok(RestoreOutcome::NothingToDo)
            }
        }
        WireStatus::Unwired | WireStatus::OccupiedBy(_) => Ok(RestoreOutcome::NothingToDo),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_claude_settings(path: &Path, command: &str) {
        std::fs::write(
            path,
            format!(r#"{{"statusLine":{{"type":"command","command":"{command}"}}}}"#),
        )
        .unwrap();
    }

    fn save_balanze_settings(path: &Path, backup: Option<&str>) {
        let mut transaction = settings::begin_update_at(path).unwrap();
        transaction.settings_mut().statusline.replaced_command = backup.map(str::to_string);
        transaction.commit().unwrap();
    }

    #[test]
    fn replace_and_restore_preserve_statusline_options() {
        let dir = tempfile::tempdir().unwrap();
        let balanze = dir.path().join("balanze.json");
        let claude = dir.path().join("claude.json");
        for stanza in [
            serde_json::json!({"type":"command","command":"old","padding":3}),
            serde_json::json!({"command":"old","padding":3}),
        ] {
            let original = serde_json::json!({"statusLine":stanza, "theme":"dark"});
            std::fs::write(&claude, original.to_string()).unwrap();
            replace_statusline_with_backup_at(
                &balanze,
                &claude,
                crate::STATUSLINE_INVOCATION,
                ClaudeSettings::set_command,
                |tx| tx.publish(),
            )
            .unwrap();
            let mut expected = original.clone();
            expected["statusLine"]["command"] = crate::STATUSLINE_INVOCATION.into();
            let current = || {
                serde_json::from_slice::<serde_json::Value>(&std::fs::read(&claude).unwrap())
                    .unwrap()
            };
            assert_eq!(current(), expected);
            restore_statusline_from_backup_at(&balanze, &claude).unwrap();
            assert_eq!(current(), original);
        }
    }

    #[test]
    fn replace_detects_intervening_edits_after_backup() {
        let dir = tempfile::tempdir().unwrap();
        let balanze = dir.path().join("balanze.json");
        let claude = dir.path().join("claude.json");
        for edited_command in ["old", "competing"] {
            write_claude_settings(&claude, "old");
            save_balanze_settings(&balanze, Some("prior"));
            let edited = serde_json::json!({"theme":"light","statusLine":{"type":"command","command":edited_command}}).to_string();
            let error = replace_statusline_with_backup_at(
                &balanze,
                &claude,
                crate::STATUSLINE_INVOCATION,
                |document, command| {
                    std::fs::write(&claude, &edited).unwrap();
                    document.set_command(command)
                },
                |tx| tx.publish(),
            )
            .unwrap_err();
            assert!(error.to_string().contains("Retry"));
            assert_eq!(std::fs::read_to_string(&claude).unwrap(), edited);
            let backup = settings::load_from(&balanze)
                .unwrap()
                .statusline
                .replaced_command;
            assert_eq!(
                backup.as_deref(),
                Some(if edited_command == "old" {
                    "prior"
                } else {
                    "old"
                })
            );
        }
    }

    #[test]
    fn replace_persists_backup_before_write_and_rolls_back_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let balanze = dir.path().join("balanze.json");
        let claude = dir.path().join("claude.json");
        save_balanze_settings(&balanze, Some("older-command"));
        write_claude_settings(&claude, "foreign-command");

        let error = replace_statusline_with_backup_at(
            &balanze,
            &claude,
            "balanze-cli statusline",
            |_, _| {
                assert_eq!(
                    settings::load_from(&balanze)
                        .unwrap()
                        .statusline
                        .replaced_command
                        .as_deref(),
                    Some("foreign-command")
                );
                Err(StatuslineError::SettingsIo {
                    path: claude.clone(),
                    source: std::io::Error::other("injected write failure"),
                })
            },
            |transaction| transaction.publish(),
        )
        .unwrap_err();

        assert!(matches!(error, StatuslineWorkflowError::Statusline(_)));
        assert_eq!(
            settings::load_from(&balanze)
                .unwrap()
                .statusline
                .replaced_command
                .as_deref(),
            Some("older-command")
        );
        assert_eq!(
            read_wire_status(&claude).unwrap(),
            WireStatus::OccupiedBy("foreign-command".to_string())
        );
    }

    #[test]
    fn replace_keeps_backup_after_publication_error_and_restore_recovers() {
        for prior_backup in [None, Some("older-command")] {
            let dir = tempfile::tempdir().unwrap();
            let balanze = dir.path().join("balanze.json");
            let claude = dir.path().join("claude.json");
            save_balanze_settings(&balanze, prior_backup);
            write_claude_settings(&claude, "foreign-command");

            let error = replace_statusline_with_backup_at(
                &balanze,
                &claude,
                "balanze-cli statusline",
                |document, invocation| {
                    // Model atomic_file's post-rename parent-sync failure:
                    // the replacement is visible even though the write fails.
                    let path = document.path.clone();
                    document.set_command(invocation)?;
                    Err(StatuslineError::SettingsIo {
                        path: path.to_path_buf(),
                        source: std::io::Error::other("injected parent sync failure"),
                    })
                },
                |_| panic!("must not roll back after publication"),
            )
            .unwrap_err();

            assert!(matches!(error, StatuslineWorkflowError::Statusline(_)));
            assert_eq!(
                read_wire_status(&claude).unwrap(),
                WireStatus::WiredToBalanze
            );
            assert_eq!(
                settings::load_from(&balanze)
                    .unwrap()
                    .statusline
                    .replaced_command
                    .as_deref(),
                Some("foreign-command")
            );
            assert_eq!(
                restore_statusline_from_backup_at(&balanze, &claude).unwrap(),
                RestoreOutcome::Restored("foreign-command".to_string())
            );
            assert_eq!(
                read_wire_status(&claude).unwrap(),
                WireStatus::OccupiedBy("foreign-command".to_string())
            );
        }
    }

    #[test]
    fn replace_keeps_backup_when_reconciliation_cannot_prove_original_remains() {
        for contents in [
            "invalid json",
            r#"{"statusLine":{"type":"command","command":"another-command"}}"#,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let balanze = dir.path().join("balanze.json");
            let claude = dir.path().join("claude.json");
            save_balanze_settings(&balanze, None);
            write_claude_settings(&claude, "foreign-command");

            let error = replace_statusline_with_backup_at(
                &balanze,
                &claude,
                "balanze-cli statusline",
                |document, _| {
                    let path = &document.path;
                    std::fs::write(path, contents).unwrap();
                    Err(StatuslineError::SettingsIo {
                        path: path.to_path_buf(),
                        source: std::io::Error::other("injected write failure"),
                    })
                },
                |_| panic!("must retain backup when reconciliation is uncertain"),
            )
            .unwrap_err();

            assert!(matches!(error, StatuslineWorkflowError::Statusline(_)));
            assert_eq!(
                settings::load_from(&balanze)
                    .unwrap()
                    .statusline
                    .replaced_command
                    .as_deref(),
                Some("foreign-command")
            );
        }
    }

    #[test]
    fn replace_reports_both_write_and_backup_rollback_failures() {
        let dir = tempfile::tempdir().unwrap();
        let balanze = dir.path().join("balanze.json");
        let claude = dir.path().join("claude.json");
        save_balanze_settings(&balanze, Some("older-command"));
        write_claude_settings(&claude, "foreign-command");

        let error = replace_statusline_with_backup_at(
            &balanze,
            &claude,
            "balanze-cli statusline",
            |_, _| {
                Err(StatuslineError::SettingsIo {
                    path: claude.clone(),
                    source: std::io::Error::other("injected Claude write failure"),
                })
            },
            |_| {
                Err(settings::SettingsError::Malformed {
                    path: balanze.clone(),
                    reason: "injected backup rollback failure".to_string(),
                })
            },
        )
        .unwrap_err();

        assert!(matches!(error, StatuslineWorkflowError::Rollback { .. }));
        let message = error.to_string();
        assert!(
            message.contains("injected Claude write failure"),
            "{message}"
        );
        assert!(
            message.contains("injected backup rollback failure"),
            "{message}"
        );
        assert_eq!(
            settings::load_from(&balanze)
                .unwrap()
                .statusline
                .replaced_command
                .as_deref(),
            Some("foreign-command"),
            "the successfully persisted displaced command remains the safest backup"
        );
    }

    #[test]
    fn replace_refuses_a_non_string_stanza_before_backup() {
        let dir = tempfile::tempdir().unwrap();
        let balanze = dir.path().join("balanze.json");
        let claude = dir.path().join("claude.json");
        save_balanze_settings(&balanze, None);
        std::fs::write(&claude, r#"{"statusLine":{"type":"command","command":42}}"#).unwrap();

        assert!(
            replace_statusline_with_backup_at(
                &balanze,
                &claude,
                "balanze-cli statusline",
                ClaudeSettings::set_command,
                |transaction| transaction.publish(),
            )
            .is_err()
        );
        assert!(
            settings::load_from(&balanze)
                .unwrap()
                .statusline
                .replaced_command
                .is_none()
        );
        assert_eq!(
            std::fs::read_to_string(&claude).unwrap(),
            r#"{"statusLine":{"type":"command","command":42}}"#
        );
    }

    #[test]
    fn restore_reconciles_an_already_restored_command() {
        let dir = tempfile::tempdir().unwrap();
        let balanze = dir.path().join("balanze.json");
        let claude = dir.path().join("claude.json");
        save_balanze_settings(&balanze, Some("foreign-command"));
        write_claude_settings(&claude, "foreign-command");

        assert_eq!(
            restore_statusline_from_backup_at(&balanze, &claude).unwrap(),
            RestoreOutcome::AlreadyRestored("foreign-command".to_string())
        );
        assert!(
            settings::load_from(&balanze)
                .unwrap()
                .statusline
                .replaced_command
                .is_none()
        );
    }

    #[test]
    fn restore_refuses_unrelated_foreign_command_and_keeps_backup() {
        let dir = tempfile::tempdir().unwrap();
        let balanze = dir.path().join("balanze.json");
        let claude = dir.path().join("claude.json");
        save_balanze_settings(&balanze, Some("saved-command"));
        write_claude_settings(&claude, "new-foreign-command");

        assert_eq!(
            restore_statusline_from_backup_at(&balanze, &claude).unwrap(),
            RestoreOutcome::Refused {
                occupying_command: "new-foreign-command".to_string()
            }
        );
        assert_eq!(
            settings::load_from(&balanze)
                .unwrap()
                .statusline
                .replaced_command
                .as_deref(),
            Some("saved-command")
        );
    }
}
