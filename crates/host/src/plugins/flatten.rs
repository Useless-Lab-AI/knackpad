//! Dissolve folders: every file below a selected folder moves up beside that
//! folder, and the folders left empty are removed. Can be undone.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{State, WebviewWindow};

use super::{Inputs, dedupe, rename};
use crate::config;
use crate::i18n::t;

/// Rows sent to the window; the counts always cover everything.
const SHOWN: usize = 500;

/// What to do with a file whose name is already taken.
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Conflict {
    Skip,
    /// `name_folder.ext`, then `name_folder_2.ext`, ...
    Rename,
    /// Send the file that has the name to the Recycle Bin. Files of the same
    /// batch never replace each other; they are renamed.
    Replace,
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Renamed,
    Replaces,
    Skipped,
}

struct Move {
    from: PathBuf,
    to: PathBuf,
    status: Status,
}

#[derive(Default)]
struct Plan {
    /// The folders being dissolved.
    folders: Vec<PathBuf>,
    moves: Vec<Move>,
    /// Every folder that goes once it is empty, parents before children.
    dirs: Vec<PathBuf>,
}

#[derive(Serialize)]
pub struct Row {
    from: String,
    to: String,
    status: Status,
}

#[derive(Serialize)]
pub struct Preview {
    folders: Vec<String>,
    /// Name conflicts first.
    rows: Vec<Row>,
    total: usize,
    moving: usize,
}

#[derive(Serialize, Debug)]
pub struct Report {
    moved: usize,
    skipped: usize,
    /// Folders that could not be removed because something is still in them.
    kept: usize,
    errors: Vec<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct Journal {
    moves: Vec<(PathBuf, PathBuf)>,
    /// Removed folders, parents before children.
    dirs: Vec<PathBuf>,
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// Files and folders below `dir`. Links are neither followed nor moved, so a
/// folder containing one stays.
fn walk(dir: &Path, files: &mut Vec<PathBuf>, dirs: &mut Vec<PathBuf>) {
    dirs.push(dir.to_path_buf());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => walk(&entry.path(), files, dirs),
            Ok(kind) if kind.is_file() => files.push(entry.path()),
            _ => {}
        }
    }
}

/// `name_folder.ext`, numbered from 2 until it is free.
fn free_name(from: &Path, parent: &Path, is_taken: impl Fn(&Path) -> bool) -> PathBuf {
    let text =
        |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let extension = from
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let base = format!(
        "{}_{}",
        text(from.file_stem()),
        text(from.parent().and_then(Path::file_name))
    );
    let mut path = parent.join(format!("{base}{extension}"));
    let mut number = 2;
    while is_taken(&path) {
        path = parent.join(format!("{base}_{number}{extension}"));
        number += 1;
    }
    path
}

fn plan(paths: &[PathBuf], conflict: Conflict) -> Plan {
    let mut plan = Plan::default();
    // Names given out by this batch.
    let mut claimed: HashSet<String> = HashSet::new();
    for folder in paths.iter().filter(|path| is_real_dir(path)) {
        // A folder inside another selected one is dissolved along with it.
        if paths
            .iter()
            .any(|other| other != folder && folder.starts_with(other))
        {
            continue;
        }
        // A drive has no parent to move files to.
        let Some(parent) = folder.parent() else {
            continue;
        };
        plan.folders.push(folder.clone());
        let mut files = Vec::new();
        walk(folder, &mut files, &mut plan.dirs);
        for from in files {
            let to = parent.join(from.file_name().unwrap_or_default());
            let in_batch = claimed.contains(&key(&to));
            let (to, status) = if !in_batch && !to.exists() {
                (to, Status::Ok)
            } else if conflict == Conflict::Skip {
                (to, Status::Skipped)
            } else if conflict == Conflict::Replace && !in_batch && to.is_file() {
                (to, Status::Replaces)
            } else {
                let taken = |path: &Path| claimed.contains(&key(path)) || path.exists();
                (free_name(&from, parent, taken), Status::Renamed)
            };
            if status != Status::Skipped {
                claimed.insert(key(&to));
            }
            plan.moves.push(Move { from, to, status });
        }
    }
    plan
}

fn execute(plan: &Plan) -> (Report, Journal) {
    let mut journal = Journal::default();
    let mut errors = Vec::new();
    for item in plan
        .moves
        .iter()
        .filter(|item| item.status != Status::Skipped)
    {
        let moved = (|| {
            if item.status == Status::Replaces {
                dedupe::recycle(&[item.to.to_string_lossy().into_owned()])?;
            }
            // `rename` would silently overwrite.
            if item.to.exists() {
                return Err(t("flatten.taken"));
            }
            std::fs::rename(&item.from, &item.to).map_err(|error| error.to_string())
        })();
        match moved {
            Ok(()) => journal.moves.push((item.from.clone(), item.to.clone())),
            Err(error) => errors.push(format!("{}: {error}", item.from.display())),
        }
    }
    // Only succeeds on empty folders, so nothing left behind can be lost.
    for dir in plan.dirs.iter().rev() {
        if std::fs::remove_dir(dir).is_ok() {
            journal.dirs.push(dir.clone());
        }
    }
    journal.dirs.reverse();
    let report = Report {
        moved: journal.moves.len(),
        skipped: plan
            .moves
            .iter()
            .filter(|item| item.status == Status::Skipped)
            .count(),
        kept: plan.dirs.len() - journal.dirs.len(),
        errors,
    };
    (report, journal)
}

/// Put folders and files back. Returns how many files were moved back.
fn undo(journal: &Journal) -> usize {
    for dir in &journal.dirs {
        let _ = std::fs::create_dir(dir);
    }
    rename::undo(&journal.moves)
}

fn journal_path() -> PathBuf {
    config::path().with_file_name("flatten-undo.json")
}

#[tauri::command(async)]
pub fn flatten_preview(
    window: WebviewWindow,
    inputs: State<Inputs>,
    conflict: Conflict,
) -> Preview {
    let mut plan = plan(&inputs.get(window.label()), conflict);
    plan.moves.sort_by_key(|item| item.status == Status::Ok);
    let row = |item: &Move| {
        // Shown from the dissolved folder down.
        let base = item.to.parent().unwrap_or(Path::new(""));
        Row {
            from: item
                .from
                .strip_prefix(base)
                .unwrap_or(&item.from)
                .to_string_lossy()
                .into_owned(),
            to: item
                .to
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            status: item.status,
        }
    };
    Preview {
        folders: plan
            .folders
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        rows: plan.moves.iter().take(SHOWN).map(row).collect(),
        total: plan.moves.len(),
        moving: plan
            .moves
            .iter()
            .filter(|item| item.status != Status::Skipped)
            .count(),
    }
}

#[tauri::command(async)]
pub fn flatten_apply(
    window: WebviewWindow,
    inputs: State<Inputs>,
    conflict: Conflict,
) -> Result<Report, String> {
    let (report, journal) = execute(&plan(&inputs.get(window.label()), conflict));
    if !journal.moves.is_empty() || !journal.dirs.is_empty() {
        let text = serde_json::to_string(&journal).map_err(|e| e.to_string())?;
        std::fs::write(journal_path(), text).map_err(|e| e.to_string())?;
    }
    Ok(report)
}

#[tauri::command]
pub fn flatten_can_undo() -> bool {
    journal_path().exists()
}

/// Undo the most recent batch. Returns the files moved back and the files the
/// batch had moved.
#[tauri::command(async)]
pub fn flatten_undo() -> Result<(usize, usize), String> {
    let text = std::fs::read_to_string(journal_path()).map_err(|_| t("flatten.nothing"))?;
    let journal: Journal = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let undone = undo(&journal);
    let _ = std::fs::remove_file(journal_path());
    Ok((undone, journal.moves.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(test: &str, files: &[&str]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("knackpad-flatten-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            // The content tells where a file came from.
            std::fs::write(&path, file).unwrap();
        }
        dir
    }

    /// Every file and folder below `dir`, relative and with `/`.
    fn tree(dir: &Path) -> Vec<String> {
        let (mut files, mut dirs) = (Vec::new(), Vec::new());
        walk(dir, &mut files, &mut dirs);
        let mut all: Vec<String> = files
            .iter()
            .chain(&dirs[1..])
            .map(|path| {
                path.strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        all.sort();
        all
    }

    fn read(path: PathBuf) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn moves_everything_up_removes_folders_and_undoes() {
        let dir = fixture(
            "all",
            &["F/a.txt", "F/x/b.txt", "F/x/y/c.txt", "other/d.txt"],
        );
        std::fs::create_dir(dir.join("F/empty")).unwrap();
        let before = tree(&dir);
        // The nested selection and the plain file make no difference.
        let paths = [dir.join("F"), dir.join("F/x"), dir.join("other/d.txt")];
        let (report, journal) = execute(&plan(&paths, Conflict::Skip));
        assert_eq!((report.moved, report.skipped, report.kept), (3, 0, 0));
        assert_eq!(
            tree(&dir),
            ["a.txt", "b.txt", "c.txt", "other", "other/d.txt"]
        );

        assert_eq!(undo(&journal), 3);
        assert_eq!(tree(&dir), before);
    }

    #[test]
    fn skipped_files_stay_with_their_folders() {
        let dir = fixture("skip", &["a.txt", "F/a.txt", "F/x/b.txt", "F/y/B.txt"]);
        let (report, _) = execute(&plan(&[dir.join("F")], Conflict::Skip));
        assert_eq!((report.moved, report.skipped, report.kept), (1, 2, 2));
        assert_eq!(
            tree(&dir),
            ["F", "F/a.txt", "F/y", "F/y/B.txt", "a.txt", "b.txt"]
        );
        assert_eq!(read(dir.join("a.txt")), "a.txt");
    }

    #[test]
    fn renames_after_the_containing_folder() {
        let dir = fixture(
            "rename",
            &[
                "a.txt",
                "a_F.txt",
                "F/a.txt",
                "F/x/a.txt",
                "F/F",
                "F/x/none",
            ],
        );
        let (report, journal) = execute(&plan(&[dir.join("F")], Conflict::Rename));
        assert_eq!((report.moved, report.kept, report.errors.len()), (4, 0, 0));
        assert_eq!(
            tree(&dir),
            ["F_F", "a.txt", "a_F.txt", "a_F_2.txt", "a_x.txt", "none"]
        );
        assert_eq!(read(dir.join("a_F_2.txt")), "F/a.txt");
        assert_eq!(undo(&journal), 4);
        assert_eq!(read(dir.join("F/x/a.txt")), "F/x/a.txt");
    }

    #[test]
    fn replacing_never_drops_a_file_of_the_batch() {
        let dir = fixture("replace", &["a.txt", "F/a.txt", "F/x/a.txt"]);
        let plan = plan(&[dir.join("F")], Conflict::Replace);
        let statuses: Vec<Status> = plan.moves.iter().map(|item| item.status).collect();
        assert_eq!(statuses, [Status::Replaces, Status::Renamed]);
    }
}
