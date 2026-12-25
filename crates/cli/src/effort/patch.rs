// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `playbook effort reset`: undoes the config changes `playbook effort apply`
//! made before 0.46.0, which removed that command, and can return every
//! component effort key to its default.
//!
//! Everything here touches playbook's own files only: the config store, and
//! `effort/` under the playbook root (backups, the ledger, the change log).
//! Claude Code's settings are never written.

use crate::common::atomic::{atomic_append, write_atomic};
use crate::common::paths::playbook_root_from;
use crate::common::time::iso_utc;
use crate::config::{keys, store, write};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Where backups, the ledger and the change log live.
pub fn dir(home: &Path) -> PathBuf {
    playbook_root_from(home).join("effort")
}

fn ledger_path(home: &Path) -> PathBuf {
    dir(home).join("ledger.json")
}

/// The change log, one JSON object per line, append only.
pub fn changes_log_path(home: &Path) -> PathBuf {
    dir(home).join("changes.log")
}

fn global_value(home: &Path, key: &str) -> Result<Option<Value>, String> {
    store::lookup(&playbook_root_from(home), key, None)
        .map(|v| v.global)
        .map_err(|e| e.to_string())
}

fn set_global(home: &Path, key: &str, value: Value) -> Result<(), String> {
    write::set(write::Tier::Global, key, &value, home, None).map_err(|e| e.to_string())
}

/// A ledger that cannot be read is treated as empty, so a damaged file never
/// blocks a reset. Entries: `{previous, applied, at}` per key.
fn load_ledger(home: &Path) -> Map<String, Value> {
    std::fs::read_to_string(ledger_path(home))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("keys").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

fn save_ledger(home: &Path, keys: &Map<String, Value>) -> Result<(), String> {
    std::fs::create_dir_all(dir(home)).map_err(|e| e.to_string())?;
    let body = serde_json::to_string_pretty(&json!({ "keys": keys })).map_err(|e| e.to_string())?;
    write_atomic(&ledger_path(home), body).map_err(|e| format!("failed to write the ledger: {e}"))
}

/// Copy every global `effort.*` key to `effort/backups/config-<time>.json`
/// before a change. Returns the file written.
fn backup(home: &Path, now: i64) -> Result<PathBuf, String> {
    let root = playbook_root_from(home);
    let mut snapshot = Map::new();
    for key in store::global_keys(&root).map_err(|e| e.to_string())? {
        if key.starts_with("effort.") {
            if let Some(v) = global_value(home, &key)? {
                snapshot.insert(key, v);
            }
        }
    }
    let dir = dir(home).join("backups");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut path = dir.join(format!("config-{now}.json"));
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("config-{now}-{n}.json"));
        n += 1;
    }
    let body = serde_json::to_string_pretty(&json!({
        "createdAt": iso_utc(now),
        "tier": "global",
        "keys": snapshot,
    }))
    .map_err(|e| e.to_string())?;
    write_atomic(&path, body).map_err(|e| format!("failed to write the backup: {e}"))?;
    Ok(path)
}

fn log_change(home: &Path, now: i64, action: &str, key: &str, from: &Value, to: &Value, why: &str) {
    let line = json!({
        "ts": iso_utc(now),
        "action": action,
        "key": key,
        "from": from,
        "to": to,
        "why": why,
    });
    atomic_append(&changes_log_path(home).to_string_lossy(), &line.to_string());
}

/// Undo what `playbook effort apply` of an older version did, and with `all`
/// set every global `effort.*` key to its default. A ledgered key the user has edited since is left alone. The
/// previous keys are backed up first and every change is logged.
pub fn reset(home: &Path, all: bool, now: i64) -> Result<String, String> {
    let ledger = load_ledger(home);
    let root = playbook_root_from(home);
    let mut targets: Vec<(String, Value, &str)> = Vec::new();
    let mut left = Vec::new();
    for (key, entry) in &ledger {
        let current = global_value(home, key)?;
        if current.as_ref() != entry.get("applied") {
            left.push(key.clone());
            continue;
        }
        let restore = match entry.get("previous") {
            Some(Value::Null) | None => keys::default_value(key).unwrap_or(Value::Null),
            Some(v) => v.clone(),
        };
        targets.push((
            key.clone(),
            restore,
            "restore the value from before the patch",
        ));
    }
    if all {
        for key in store::global_keys(&root).map_err(|e| e.to_string())? {
            if key.starts_with("effort.")
                && key != super::KEY
                && !targets.iter().any(|(k, _, _)| *k == key)
            {
                if let Some(default) = keys::default_value(&key) {
                    if global_value(home, &key)?.as_ref() != Some(&default) {
                        targets.push((key, default, "reset to the default"));
                    }
                }
            }
        }
    }
    let backup_path = if targets.is_empty() && ledger.is_empty() {
        None
    } else {
        Some(backup(home, now)?)
    };
    let mut restored = Vec::new();
    for (key, value, why) in targets {
        let before = global_value(home, &key)?.unwrap_or(Value::Null);
        set_global(home, &key, value.clone())?;
        log_change(home, now, "reset", &key, &before, &value, why);
        restored.push(key);
    }
    if !ledger.is_empty() {
        save_ledger(home, &Map::new())?;
    }
    let mut msg = if restored.is_empty() {
        "nothing to reset".to_string()
    } else {
        format!("reset {} key(s): {}", restored.len(), restored.join(", "))
    };
    if !left.is_empty() {
        msg.push_str(&format!(
            ". Left alone because you changed them since: {}",
            left.join(", ")
        ));
    }
    if let Some(p) = backup_path {
        msg.push_str(&format!(". Backup: {}", p.display()));
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::test_support::scratch_dir;

    fn home(tag: &str) -> PathBuf {
        let h = scratch_dir(tag);
        std::fs::create_dir_all(&h).unwrap();
        h
    }

    fn cfg(h: &Path, key: &str) -> Option<Value> {
        global_value(h, key).unwrap()
    }

    /// Sets `key` to `applied` and records it in the ledger with `previous`,
    /// as `playbook effort apply` of an older version did.
    fn applied_earlier(h: &Path, key: &str, previous: Value, applied: &str) {
        set_global(h, key, json!(applied)).unwrap();
        let mut ledger = load_ledger(h);
        ledger.insert(
            key.to_string(),
            json!({ "previous": previous, "applied": applied, "at": iso_utc(1) }),
        );
        save_ledger(h, &ledger).unwrap();
    }

    #[test]
    fn reset_restores_the_value_from_before_the_patch() {
        // Arrange
        let h = home("effort-reset-roundtrip");
        applied_earlier(&h, "effort.agents.critic", json!("high"), "medium");
        applied_earlier(&h, "effort.agents.implementer", Value::Null, "medium");

        // Act
        let msg = reset(&h, false, 102).unwrap();

        // Assert
        assert!(msg.contains("reset 2 key(s)"), "{msg}");
        assert_eq!(cfg(&h, "effort.agents.critic"), Some(json!("high")));
        assert_eq!(cfg(&h, "effort.agents.implementer"), Some(json!("auto")));
        assert!(load_ledger(&h).is_empty());
        assert_eq!(reset(&h, false, 103).unwrap(), "nothing to reset");
    }

    #[test]
    fn reset_leaves_a_key_the_user_edited_by_hand() {
        // Arrange
        let h = home("effort-reset-edited");
        applied_earlier(&h, "effort.agents.implementer", Value::Null, "medium");
        set_global(&h, "effort.agents.implementer", json!("low")).unwrap();

        // Act
        let msg = reset(&h, false, 101).unwrap();

        // Assert
        assert!(msg.contains("Left alone"), "{msg}");
        assert_eq!(cfg(&h, "effort.agents.implementer"), Some(json!("low")));
    }

    #[test]
    fn reset_all_returns_every_effort_key_to_its_default() {
        // Arrange
        let h = home("effort-reset-all");
        set_global(&h, "effort.agents.reviewer", json!("low")).unwrap();
        set_global(&h, "effort.commands.fix", json!("high")).unwrap();
        set_global(&h, "effort.max", json!("medium")).unwrap();

        // Act
        reset(&h, true, 100).unwrap();

        // Assert
        assert_eq!(cfg(&h, "effort.agents.reviewer"), Some(json!("auto")));
        assert_eq!(cfg(&h, "effort.commands.fix"), Some(json!("auto")));
        // The global ceiling is not a component key, so reset-all leaves it.
        assert_eq!(cfg(&h, "effort.max"), Some(json!("medium")));
    }

    #[test]
    fn nothing_outside_the_playbook_root_is_written() {
        // Arrange
        let h = home("effort-reset-scope");
        let claude = h.join(".claude");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(claude.join("settings.json"), "{}").unwrap();
        applied_earlier(&h, "effort.agents.implementer", Value::Null, "medium");

        // Act
        reset(&h, true, 101).unwrap();

        // Assert
        assert_eq!(
            std::fs::read_to_string(claude.join("settings.json")).unwrap(),
            "{}"
        );
        assert_eq!(std::fs::read_dir(&claude).unwrap().count(), 1);
    }

    #[test]
    fn a_damaged_ledger_does_not_block_reset() {
        let h = home("effort-reset-badledger");
        std::fs::create_dir_all(dir(&h)).unwrap();
        std::fs::write(ledger_path(&h), "{not json").unwrap();
        assert_eq!(reset(&h, false, 100).unwrap(), "nothing to reset");
    }

    #[test]
    fn a_reset_writes_a_backup_a_log_line_and_no_temp_files() {
        // Arrange
        let h = home("effort-reset-atomic");
        applied_earlier(&h, "effort.agents.implementer", Value::Null, "medium");

        // Act
        reset(&h, false, 100).unwrap();

        // Assert
        for d in [dir(&h), dir(&h).join("backups")] {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                assert!(!e.file_name().to_string_lossy().ends_with(".tmp"));
            }
        }
        assert_eq!(
            std::fs::read_dir(dir(&h).join("backups")).unwrap().count(),
            1
        );
        let log = std::fs::read_to_string(changes_log_path(&h)).unwrap();
        assert!(log.contains("\"action\":\"reset\""), "{log}");
    }
}
