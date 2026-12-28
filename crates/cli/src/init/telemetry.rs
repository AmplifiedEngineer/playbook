// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Removes the OpenTelemetry variables that an earlier playbook wrote into the
//! `env` block of `settings.json`. They are recorded in
//! `~/.ae/playbook/telemetry-env.json`. Only a key that still holds the
//! recorded value goes, and a value that playbook replaced comes back.

use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn marker_path(home: &Path) -> PathBuf {
    crate::common::paths::playbook_root_from(home).join("telemetry-env.json")
}

pub(crate) fn load(path: &Path) -> Result<Map<String, Value>, String> {
    if !path.is_file() {
        return Ok(Map::new());
    }
    let text =
        fs::read_to_string(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(format!("{} is not a JSON object", path.display())),
    }
}

/// Copies `path` to `.bak.<epoch>` (kept when one exists) and writes `root`.
pub(crate) fn write_with_backup(
    path: &Path,
    root: Map<String, Value>,
    epoch: u64,
) -> Result<(), String> {
    if path.is_file() {
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let backup = path.with_file_name(format!("{name}.bak.{epoch}"));
        if !backup.exists() {
            fs::copy(path, &backup)
                .map_err(|e| format!("could not back up {}: {e}", path.display()))?;
        }
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    }
    let text = format!("{:#}\n", Value::Object(root));
    // A new settings file starts owner-only; an existing one keeps its mode.
    let written = if path.is_file() {
        // Writing the target keeps a symlinked settings file a symlink.
        let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        crate::common::atomic::write_atomic(&target, text)
    } else {
        crate::common::atomic::write_atomic_private(path, text)
    };
    written.map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// Writes `root` as [`write_with_backup`] does, sorting its keys first when
/// `was_sorted`: the settings merge writes them sorted, and a file that is
/// sorted stays sorted, so the next merge finds nothing to reorder.
pub(crate) fn write_keeping_order(
    path: &Path,
    mut root: Map<String, Value>,
    was_sorted: bool,
    epoch: u64,
) -> Result<(), String> {
    if was_sorted {
        let mut entries: Vec<(String, Value)> = std::mem::take(&mut root).into_iter().collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        root.extend(entries);
    }
    write_with_backup(path, root, epoch)
}

/// The marker key that holds the values setup replaced, by variable name.
const REPLACED: &str = "_replaced";

/// The marker key that holds the `IS_DEMO` value setup removed, by variable
/// name, so uninstall can put it back.
const REMOVED: &str = "_removed";

/// The entries of a record that name a written key, not its meta entries.
fn recorded_keys(record: &Map<String, Value>) -> impl Iterator<Item = (&String, &Value)> {
    record
        .iter()
        .filter(|(k, _)| *k != REPLACED && *k != REMOVED)
}

/// What `remove` did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub keys: usize,
    /// Keys put back that setup had removed (`IS_DEMO`).
    pub restored: usize,
    pub backup: Option<PathBuf>,
}

/// Removes the recorded keys that still hold the value written.
/// `dry_run` only counts.
pub fn remove(
    home: &Path,
    settings_path: &Path,
    epoch: u64,
    dry_run: bool,
) -> Result<Removed, String> {
    let marker = marker_path(home);
    let written = load(&marker)?;
    if written.is_empty() {
        return Ok(Removed::default());
    }
    let mut root = load(settings_path)?;
    let mut keys = 0;
    let mut restored = 0;
    let mut emptied = false;
    let removed_by_setup = written
        .get(REMOVED)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if !removed_by_setup.is_empty() && !root.contains_key("env") {
        root.insert("env".to_string(), Value::Object(Map::new()));
    }
    if let Some(env) = root.get_mut("env").and_then(Value::as_object_mut) {
        let replaced = written
            .get(REPLACED)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (k, v) in recorded_keys(&written) {
            if env.get(k) == Some(v) {
                env.remove(k);
                keys += 1;
                if let Some(old) = replaced.get(k) {
                    env.insert(k.clone(), old.clone());
                }
            }
        }
        // A value the user put there since stays.
        for (k, old) in &removed_by_setup {
            if !env.contains_key(k) {
                env.insert(k.clone(), old.clone());
                restored += 1;
            }
        }
        emptied = keys > 0 && env.is_empty();
    }
    if emptied {
        root.remove("env");
    }
    let mut out = Removed {
        keys,
        restored,
        backup: None,
    };
    if dry_run {
        return Ok(out);
    }
    if keys > 0 || restored > 0 {
        write_with_backup(settings_path, root, epoch)?;
        let name = settings_path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        out.backup = Some(settings_path.with_file_name(format!("{name}.bak.{epoch}")));
    }
    let _ = fs::remove_file(&marker);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::test_support::scratch_dir;
    use serde_json::json;

    const EPOCH: u64 = 100;
    const SWITCH: &str = "CLAUDE_CODE_ENABLE_TELEMETRY";
    const ENDPOINT: &str = "OTEL_EXPORTER_OTLP_ENDPOINT";
    const LOCAL: &str = "http://127.0.0.1:4318";

    /// A home whose settings hold `env` and whose record holds `record`.
    fn setup(name: &str, env: &Value, record: Option<&Value>) -> (PathBuf, PathBuf) {
        let home = scratch_dir(name);
        let settings = home.join(".claude/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, json!({"model": "opus", "env": env}).to_string()).unwrap();
        if let Some(record) = record {
            let marker = marker_path(&home);
            fs::create_dir_all(marker.parent().unwrap()).unwrap();
            fs::write(marker, record.to_string()).unwrap();
        }
        (home, settings)
    }

    fn settings_of(path: &Path) -> Value {
        Value::Object(load(path).unwrap())
    }

    #[test]
    fn remove_takes_out_exactly_what_was_written_and_keeps_the_rest() {
        // Arrange
        let written = json!({SWITCH: "1", ENDPOINT: LOCAL});
        let env = json!({SWITCH: "1", ENDPOINT: LOCAL, "FOO": "1"});
        let (home, settings) = setup("tel-remove", &env, Some(&written));

        // Act
        let removed = remove(&home, &settings, EPOCH, false).unwrap();

        // Assert
        assert_eq!(removed.keys, 2);
        assert!(removed.backup.is_some_and(|b| b.is_file()));
        assert_eq!(
            settings_of(&settings),
            json!({"model": "opus", "env": {"FOO": "1"}})
        );
        assert!(!marker_path(&home).exists());
    }

    #[test]
    fn an_env_block_that_held_only_written_keys_goes_too() {
        // Arrange
        let written = json!({SWITCH: "1"});
        let (home, settings) = setup("tel-empty", &written, Some(&written));

        // Act
        remove(&home, &settings, EPOCH, false).unwrap();

        // Assert
        assert_eq!(settings_of(&settings), json!({"model": "opus"}));
    }

    #[test]
    fn remove_keeps_a_key_the_user_changed_since() {
        // Arrange
        let written = json!({SWITCH: "1", ENDPOINT: LOCAL});
        let env = json!({SWITCH: "1", ENDPOINT: "https://mine.example"});
        let (home, settings) = setup("tel-changed", &env, Some(&written));

        // Act
        let removed = remove(&home, &settings, EPOCH, false).unwrap();

        // Assert
        assert_eq!(removed.keys, 1);
        assert_eq!(
            settings_of(&settings)["env"],
            json!({ENDPOINT: "https://mine.example"})
        );
    }

    #[test]
    fn remove_puts_back_the_replaced_and_the_removed_value() {
        // Arrange
        let written = json!({
            SWITCH: "1",
            REPLACED: {SWITCH: "0"},
            REMOVED: {"IS_DEMO": "1"},
        });
        let (home, settings) = setup("tel-restore", &json!({SWITCH: "1"}), Some(&written));

        // Act
        let removed = remove(&home, &settings, EPOCH, false).unwrap();

        // Assert
        assert_eq!((removed.keys, removed.restored), (1, 1));
        assert_eq!(
            settings_of(&settings)["env"],
            json!({SWITCH: "0", "IS_DEMO": "1"})
        );
    }

    #[test]
    fn a_value_the_user_set_after_setup_removed_it_stays() {
        // Arrange
        let written = json!({SWITCH: "1", REMOVED: {"IS_DEMO": "1"}});
        let env = json!({SWITCH: "1", "IS_DEMO": "0"});
        let (home, settings) = setup("tel-demo-user", &env, Some(&written));

        // Act
        let removed = remove(&home, &settings, EPOCH, false).unwrap();

        // Assert
        assert_eq!(removed.restored, 0);
        assert_eq!(settings_of(&settings)["env"], json!({"IS_DEMO": "0"}));
    }

    #[test]
    fn remove_without_a_record_changes_nothing() {
        // Arrange
        let (home, settings) = setup("tel-none", &json!({SWITCH: "1"}), None);
        let before = fs::read_to_string(&settings).unwrap();

        // Act
        let removed = remove(&home, &settings, EPOCH, false).unwrap();

        // Assert
        assert_eq!(removed, Removed::default());
        assert_eq!(fs::read_to_string(&settings).unwrap(), before);
    }

    #[test]
    fn a_dry_run_counts_and_writes_nothing() {
        // Arrange
        let written = json!({SWITCH: "1"});
        let (home, settings) = setup("tel-dry", &written, Some(&written));
        let before = fs::read_to_string(&settings).unwrap();

        // Act
        let removed = remove(&home, &settings, EPOCH, true).unwrap();

        // Assert
        assert_eq!((removed.keys, removed.backup), (1, None));
        assert_eq!(fs::read_to_string(&settings).unwrap(), before);
        assert!(marker_path(&home).is_file());
    }
}
