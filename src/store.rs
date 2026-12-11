//! Local persistence. The whole library is one JSON document, written
//! atomically so a crash mid-save cannot corrupt the previous one.
//!
//! Alongside the live document we keep rotating daily backups under
//! `<data_dir>/backups/`, one snapshot per day and a bounded retention window.
//! Backups are best-effort: a failure to snapshot must never fail a save.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::model::{Library, seed_library};

/// How many daily snapshots to retain in `<data_dir>/backups`.
const BACKUP_RETENTION: usize = 14;

fn app_dir_with(windows: bool, env: impl Fn(&str) -> Option<String>, app: &str) -> PathBuf {
    if windows {
        if let Some(appdata) = env("APPDATA") {
            return PathBuf::from(appdata).join(app);
        }
    }
    let home = if windows {
        env("USERPROFILE").or_else(|| env("HOME"))
    } else {
        env("HOME").or_else(|| env("USERPROFILE"))
    }
    .unwrap_or_else(|| ".".into());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join(app)
}

fn data_dir_with(windows: bool, env: impl Fn(&str) -> Option<String>) -> PathBuf {
    if let Some(dir) = env("TROVE_DATA_DIR").or_else(|| env("OPHEL_DATA_DIR")) {
        return PathBuf::from(dir);
    }
    app_dir_with(windows, env, "Trove")
}

fn legacy_data_dir_with(windows: bool, env: impl Fn(&str) -> Option<String>) -> PathBuf {
    app_dir_with(windows, env, "Ophel Atlas")
}

/// Copies the pre-rename library into `new` when `new` has none yet.
///
/// Returns true when the caller should use `new`; false only when the legacy
/// library exists but could not be copied, in which case the old directory
/// must stay in use so the data does not appear lost. The legacy directory is
/// never deleted.
fn migrate_legacy_library(new: &Path, old: &Path) -> bool {
    if new.join("library.json").is_file() {
        return true;
    }
    if !old.join("library.json").is_file() {
        return true;
    }
    if fs::create_dir_all(new).is_err() {
        return false;
    }
    if fs::copy(old.join("library.json"), new.join("library.json")).is_err() {
        return false;
    }
    copy_dir_best_effort(&old.join("backups"), &new.join("backups"));
    true
}

fn copy_dir_best_effort(from: &Path, to: &Path) {
    let Ok(entries) = fs::read_dir(from) else {
        return;
    };
    let _ = fs::create_dir_all(to);
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            let _ = fs::copy(&path, to.join(entry.file_name()));
        }
    }
}

pub fn data_dir() -> PathBuf {
    let env = |key: &str| std::env::var(key).ok();
    let windows = cfg!(target_os = "windows");
    if env("TROVE_DATA_DIR").is_some() || env("OPHEL_DATA_DIR").is_some() {
        return data_dir_with(windows, &env);
    }
    let new = data_dir_with(windows, &env);
    let old = legacy_data_dir_with(windows, &env);
    if migrate_legacy_library(&new, &old) {
        new
    } else {
        old
    }
}

/// Cross-platform user home. Windows sets `USERPROFILE`; Unix uses `HOME`.
pub(crate) fn home_dir() -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
}

pub fn library_path() -> PathBuf {
    data_dir().join("library.json")
}

/// Directory holding the rotating local backups.
pub fn backups_dir() -> PathBuf {
    data_dir().join("backups")
}

/// A dated snapshot found under `<data_dir>/backups`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupInfo {
    /// The date encoded in the backup filename.
    pub date: chrono::NaiveDate,
    /// Full path to the snapshot file.
    pub path: PathBuf,
    /// Size of the snapshot file in bytes.
    pub bytes: u64,
}

/// Loads the library, seeding a demo library on first launch.
pub fn load() -> (Library, Option<String>) {
    let path = library_path();
    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<Library>(&raw) {
            Ok(library) => (library, None),
            Err(error) => {
                // Keep the unreadable file for inspection instead of silently
                // overwriting it with a fresh seed.
                let backup = path.with_extension("json.broken");
                let _ = fs::copy(&path, &backup);
                (
                    seed_library(),
                    Some(format!(
                        "本地数据无法读取（已备份到 {}）：{error}",
                        backup.display()
                    )),
                )
            }
        },
        Err(_) => {
            let library = seed_library();
            let _ = save(&library);
            (library, None)
        }
    }
}

pub fn save(library: &Library) -> Result<(), String> {
    save_to(&data_dir(), library)
}

/// Atomic save into an explicit data directory. `save` delegates here with the
/// configured data directory; tests use it directly so they never touch env
/// vars.
fn save_to(dir: &Path, library: &Library) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| format!("创建数据目录失败：{error}"))?;
    let path = dir.join("library.json");
    let temporary = dir.join("library.json.tmp");
    let json = serde_json::to_string_pretty(library).map_err(|error| error.to_string())?;
    fs::write(&temporary, json).map_err(|error| format!("写入失败：{error}"))?;
    fs::rename(&temporary, &path).map_err(|error| format!("保存失败：{error}"))?;
    // Best-effort daily snapshot; errors are logged and swallowed so a failed
    // backup can never surface as a failed save.
    maybe_snapshot_daily(&dir.join("backups"), &path);
    Ok(())
}

/// Creates at most one backup per local day, then enforces retention.
///
/// Failures are logged and ignored; this is intentionally best-effort.
fn maybe_snapshot_daily(backups: &Path, source: &Path) {
    let today = chrono::Local::now().date_naive();
    if let Err(error) = snapshot_backup(backups, source, today) {
        eprintln!("创建本地备份失败（已忽略）：{error}");
        return;
    }
    if let Err(error) = prune_backups(backups, BACKUP_RETENTION) {
        eprintln!("清理旧备份失败（已忽略）：{error}");
    }
}

/// Canonical filename for the snapshot taken on `date`.
fn backup_name(date: chrono::NaiveDate) -> String {
    format!("library-{}.json", date.format("%Y-%m-%d"))
}

/// Copies `source` into `backups/library-<date>.json`, unless a snapshot for
/// that date already exists. Missing parent directories are created.
///
/// The copy is staged through a temporary file and renamed into place so an
/// interrupted copy cannot leave a truncated backup behind.
pub fn snapshot_backup(backups: &Path, source: &Path, date: chrono::NaiveDate) -> io::Result<()> {
    fs::create_dir_all(backups)?;
    let name = backup_name(date);
    let destination = backups.join(&name);
    if destination.exists() {
        return Ok(());
    }
    let temporary = backups.join(format!("{name}.tmp"));
    fs::copy(source, &temporary)?;
    fs::rename(&temporary, &destination)?;
    Ok(())
}

/// Keeps the newest `keep` `library-YYYY-MM-DD.json` files in `backups` and
/// removes the rest. Files that do not match the dated backup naming scheme
/// are ignored.
pub fn prune_backups(backups: &Path, keep: usize) -> io::Result<()> {
    let entries = match fs::read_dir(backups) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };

    let mut dated: Vec<(chrono::NaiveDate, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        let Some(stem) = file_name
            .strip_prefix("library-")
            .and_then(|name| name.strip_suffix(".json"))
        else {
            continue;
        };
        let Ok(date) = chrono::NaiveDate::parse_from_str(stem, "%Y-%m-%d") else {
            continue;
        };
        dated.push((date, entry.path()));
    }

    // Filenames are zero-padded dates, so ordering by date matches filename
    // ordering; we sort explicitly on the parsed date to be robust.
    dated.sort_by_key(|left| left.0);
    let remove_count = dated.len().saturating_sub(keep);
    for (_, path) in dated.into_iter().take(remove_count) {
        fs::remove_file(path)?;
    }
    Ok(())
}

// ==================== Backup browsing and restore ====================

/// Parses a `library-YYYY-MM-DD.json` filename into its date.
fn parse_backup_name(file_name: &str) -> Option<chrono::NaiveDate> {
    let stem = file_name.strip_prefix("library-")?.strip_suffix(".json")?;
    chrono::NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok()
}

/// All dated backups in `<data_dir>/backups`, newest first. Unreadable or
/// missing directories yield an empty list; unrelated files are ignored.
pub fn list_backups() -> Vec<BackupInfo> {
    list_backups_in(&backups_dir())
}

fn list_backups_in(backups: &Path) -> Vec<BackupInfo> {
    let entries = match fs::read_dir(backups) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!("读取备份目录失败（已忽略）：{error}");
            }
            return Vec::new();
        }
    };

    let mut backups_list = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        let Some(date) = parse_backup_name(file_name) else {
            continue;
        };
        let bytes = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
        backups_list.push(BackupInfo {
            date,
            path: entry.path(),
            bytes,
        });
    }
    backups_list.sort_by(|left, right| {
        right
            .date
            .cmp(&left.date)
            .then_with(|| right.path.cmp(&left.path))
    });
    backups_list
}

/// Parses the backup taken on `date` from `<data_dir>/backups`.
#[allow(dead_code)] // parsed backups are used by tests and by restore internals.
pub fn read_backup(date: chrono::NaiveDate) -> Result<Library, String> {
    read_backup_in(&backups_dir(), date)
}

fn read_backup_in(backups: &Path, date: chrono::NaiveDate) -> Result<Library, String> {
    let Some(info) = list_backups_in(backups)
        .into_iter()
        .find(|info| info.date == date)
    else {
        return Err(format!(
            "没有找到 {} 的备份（备份目录：{}）",
            date.format("%Y-%m-%d"),
            backups.display()
        ));
    };
    let raw = fs::read_to_string(&info.path)
        .map_err(|error| format!("读取备份 {} 失败：{error}", info.path.display()))?;
    serde_json::from_str(&raw)
        .map_err(|error| format!("备份文件 {} 无法解析为书库：{error}", info.path.display()))
}

/// Restores the backup taken on `date` as the live library.
///
/// Before overwriting, the current `library.json` is copied to
/// `library.json.before-restore` so a bad restore can be undone. The write
/// itself goes through the same atomic save used by the rest of the app.
pub fn restore_backup(date: chrono::NaiveDate) -> Result<Library, String> {
    restore_backup_in(&data_dir(), date)
}

fn restore_backup_in(dir: &Path, date: chrono::NaiveDate) -> Result<Library, String> {
    let library = read_backup_in(&dir.join("backups"), date)?;

    let current = dir.join("library.json");
    if current.exists() {
        let safety = dir.join("library.json.before-restore");
        fs::copy(&current, &safety)
            .map_err(|error| format!("创建还原前副本 {} 失败：{error}", safety.display()))?;
    }

    save_to(dir, &library)?;
    Ok(library)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A per-invocation unique directory under the system temp dir.
    fn unique_dir() -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before unix epoch")
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "ophel-store-test-{}-{nanos}-{counter}",
            std::process::id()
        ))
    }

    #[test]
    fn data_dir_prefers_override_then_platform_location() {
        assert_eq!(
            data_dir_with(true, |key| (key == "TROVE_DATA_DIR")
                .then(|| "/tmp/trove-x".into())),
            PathBuf::from("/tmp/trove-x")
        );
        // The pre-rename override keeps working for existing setups.
        assert_eq!(
            data_dir_with(true, |key| (key == "OPHEL_DATA_DIR")
                .then(|| "/tmp/ophel-x".into())),
            PathBuf::from("/tmp/ophel-x")
        );
        assert_eq!(
            data_dir_with(true, |key| (key == "APPDATA")
                .then(|| r"C:\Users\me\AppData\Roaming".into())),
            PathBuf::from(r"C:\Users\me\AppData\Roaming").join("Trove")
        );
        // On Windows the native profile wins over a shell-provided HOME.
        assert_eq!(
            data_dir_with(true, |key| match key {
                "USERPROFILE" => Some(r"C:\Users\me".into()),
                "HOME" => Some("/c/Users/me".into()),
                _ => None,
            }),
            PathBuf::from(r"C:\Users\me")
                .join("Library")
                .join("Application Support")
                .join("Trove")
        );
        assert_eq!(
            data_dir_with(false, |key| (key == "HOME").then(|| "/Users/me".into())),
            PathBuf::from("/Users/me/Library/Application Support/Trove")
        );
    }

    #[test]
    fn copies_a_legacy_library_into_the_new_data_dir() {
        let root = unique_dir();
        let old = root.join("Ophel Atlas");
        let new = root.join("Trove");
        fs::create_dir_all(old.join("backups")).expect("legacy dir");
        fs::write(old.join("library.json"), r#"{"version":1}"#).expect("legacy library");
        fs::write(old.join("backups").join("library-2026-12-12.json"), "{}")
            .expect("legacy backup");

        assert!(
            migrate_legacy_library(&new, &old),
            "migration should succeed"
        );
        assert_eq!(
            fs::read_to_string(new.join("library.json")).expect("migrated library"),
            r#"{"version":1}"#
        );
        assert!(
            new.join("backups")
                .join("library-2026-12-12.json")
                .is_file()
        );
        // The original stays in place as a manual fallback.
        assert!(old.join("library.json").is_file());

        // Idempotent: a second call leaves the migrated copy alone.
        assert!(migrate_legacy_library(&new, &old));
    }

    /// Sorted names of dated backup files currently present.
    fn backup_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read backups dir")
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with("library-") && name.ends_with(".json"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn snapshots_once_per_day_and_prunes_to_retention() {
        let root = unique_dir();
        fs::create_dir_all(&root).expect("create temp root");
        let source = root.join("library.json");
        fs::write(&source, r#"{"version":1}"#).expect("write source");
        let backups = root.join("backups");

        // Same date twice: only one snapshot should exist, with source contents.
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 11).expect("valid date");
        snapshot_backup(&backups, &source, today).expect("first snapshot");
        snapshot_backup(&backups, &source, today).expect("duplicate snapshot is a no-op");
        let today_name = format!("library-{}.json", today.format("%Y-%m-%d"));
        assert_eq!(backup_files(&backups), vec![today_name.clone()]);
        assert_eq!(
            fs::read_to_string(backups.join(&today_name)).expect("read snapshot"),
            r#"{"version":1}"#
        );

        // 20 older daily snapshots, for 21 dated files total.
        for day in 1u32..=20 {
            let date = chrono::NaiveDate::from_ymd_opt(2025, 12, day).expect("valid date");
            snapshot_backup(&backups, &source, date).expect("older snapshot");
        }
        // An unrelated file must be ignored by pruning.
        fs::write(backups.join("notes.txt"), "keep me").expect("write unrelated file");
        assert_eq!(backup_files(&backups).len(), 21);

        prune_backups(&backups, 14).expect("prune");

        let kept = backup_files(&backups);
        assert_eq!(kept.len(), 14, "only the newest 14 backups remain");
        assert!(kept.contains(&today_name), "newest backup kept");
        assert!(
            kept.contains(&"library-2025-12-08.json".to_string()),
            "14th newest backup kept"
        );
        assert!(
            !kept.contains(&"library-2025-12-07.json".to_string()),
            "older backups pruned"
        );
        assert!(
            backups.join("notes.txt").exists(),
            "unrelated files are not pruned"
        );

        fs::remove_dir_all(&root).expect("cleanup temp root");
    }

    fn serialized(library: &Library) -> String {
        serde_json::to_string_pretty(library).expect("serialize library")
    }

    fn write_library(path: &Path, library: &Library) {
        fs::write(path, serialized(library)).expect("write library JSON");
    }

    fn date(year: i32, month: u32, day: u32) -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
    }

    #[test]
    fn lists_dated_backups_newest_first_and_ignores_unrelated_files() {
        let root = unique_dir();
        let backups = root.join("backups");
        fs::create_dir_all(&backups).expect("create backups dir");

        for (name, body) in [
            ("library-2025-12-31.json", r#"{"version":1}"#),
            ("library-2026-01-02.json", r#"{"version":2}"#),
            ("library-2026-12-11.json", r#"{"version":3}"#),
        ] {
            fs::write(backups.join(name), body).expect("write backup");
        }
        // Files that must never show up in the browsing list.
        fs::write(backups.join("notes.txt"), "not a backup").expect("write unrelated file");
        fs::write(backups.join("library-index.json"), "{}").expect("write unrelated library file");
        fs::write(backups.join("library-2026-13-01.json"), "{}").expect("write invalid date");
        fs::write(backups.join("library-2026-01-03.json.tmp"), "{}").expect("write temp file");
        fs::create_dir(backups.join("library-2026-01-04.json")).expect("create directory");

        let list = list_backups_in(&backups);
        let dates: Vec<String> = list
            .iter()
            .map(|info| info.date.format("%Y-%m-%d").to_string())
            .collect();
        assert_eq!(
            dates,
            vec!["2026-12-11", "2026-01-02", "2025-12-31"],
            "newest backup comes first"
        );
        assert_eq!(
            list[0].path,
            backups.join("library-2026-12-11.json"),
            "path points at the snapshot file"
        );
        assert_eq!(
            list[0].bytes,
            r#"{"version":3}"#.len() as u64,
            "bytes reports the file size"
        );

        assert!(
            list_backups_in(&root.join("missing")).is_empty(),
            "a missing backups directory yields an empty list"
        );

        fs::remove_dir_all(&root).expect("cleanup temp root");
    }

    #[test]
    fn read_and_restore_round_trip_keeps_before_restore_copy() {
        let root = unique_dir();
        let backups = root.join("backups");
        fs::create_dir_all(&backups).expect("create backups dir");
        let snapshot_date = date(2026, 12, 11);

        let mut backup_library = seed_library();
        backup_library.conversations.truncate(1);
        write_library(&backups.join(backup_name(snapshot_date)), &backup_library);

        // A different current library that the restore must overwrite.
        let mut current = Library::default();
        current.settings.dark = true;
        current.settings.accent = 3;
        save_to(&root, &current).expect("save current library");

        let read = read_backup_in(&backups, snapshot_date).expect("read backup");
        assert_eq!(serialized(&read), serialized(&backup_library));

        let restored = restore_backup_in(&root, snapshot_date).expect("restore backup");
        assert_eq!(serialized(&restored), serialized(&backup_library));

        let live: Library = serde_json::from_str(
            &fs::read_to_string(root.join("library.json")).expect("read live library"),
        )
        .expect("parse live library");
        assert_eq!(serialized(&live), serialized(&backup_library));

        let safety = root.join("library.json.before-restore");
        assert!(safety.exists(), "pre-restore copy is written");
        let before: Library =
            serde_json::from_str(&fs::read_to_string(&safety).expect("read pre-restore copy"))
                .expect("parse pre-restore copy");
        assert_eq!(
            serialized(&before),
            serialized(&current),
            "pre-restore copy holds the library as it was before the restore"
        );

        fs::remove_dir_all(&root).expect("cleanup temp root");
    }

    #[test]
    fn corrupt_and_missing_backups_report_helpful_errors() {
        let root = unique_dir();
        let backups = root.join("backups");
        fs::create_dir_all(&backups).expect("create backups dir");
        let snapshot_date = date(2026, 12, 11);
        fs::write(
            backups.join(backup_name(snapshot_date)),
            "{ definitely not json",
        )
        .expect("write corrupt backup");

        let error = read_backup_in(&backups, snapshot_date).expect_err("corrupt backup fails");
        assert!(
            error.contains("2026-12-11"),
            "error names the requested date: {error}"
        );
        assert!(
            error.contains("无法解析"),
            "error explains the file could not be parsed: {error}"
        );

        // A corrupt restore must not touch the live library.
        let mut current = Library::default();
        current.settings.dark = true;
        save_to(&root, &current).expect("save current library");
        assert!(
            restore_backup_in(&root, snapshot_date).is_err(),
            "corrupt backup cannot be restored"
        );
        let live: Library = serde_json::from_str(
            &fs::read_to_string(root.join("library.json")).expect("read live library"),
        )
        .expect("parse live library");
        assert_eq!(serialized(&live), serialized(&current));
        assert!(
            !root.join("library.json.before-restore").exists(),
            "no pre-restore copy is written when the backup cannot be read"
        );

        let missing_error =
            read_backup_in(&backups, date(2020, 1, 1)).expect_err("missing backup fails");
        assert!(
            missing_error.contains("没有找到"),
            "missing backup error names the date and directory: {missing_error}"
        );

        fs::remove_dir_all(&root).expect("cleanup temp root");
    }
}
