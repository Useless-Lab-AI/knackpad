//! Batch rename: the window edits one name per line, this module plans and
//! performs the renames and can undo the last batch.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use tauri::{State, WebviewWindow};

use super::Inputs;
use crate::config;
use crate::i18n::{t, tf};

#[derive(Serialize)]
pub struct Item {
    name: String,
    is_dir: bool,
    /// Milliseconds since the Unix epoch.
    modified: u64,
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Unchanged,
    Ok,
    /// Not a legal Windows file name.
    Invalid,
    /// Another item in this batch ends up with the same name.
    Duplicate,
    /// A file that is not part of this batch already has the name.
    Exists,
}

#[derive(Serialize, Debug)]
pub struct PlanItem {
    old: String,
    new: String,
    status: Status,
}

#[derive(Serialize, Default, Debug)]
pub struct Report {
    renamed: usize,
    skipped: usize,
    errors: Vec<String>,
}

type Journal = Vec<(PathBuf, PathBuf)>;

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn is_valid(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
}

pub fn plan(paths: &[PathBuf], names: &[String]) -> Result<Vec<PlanItem>, String> {
    if paths.len() != names.len() {
        return Err(tf(
            "rename.lines",
            &[("lines", &names.len()), ("files", &paths.len())],
        ));
    }
    let targets: Vec<PathBuf> = paths
        .iter()
        .zip(names)
        .map(|(p, n)| p.with_file_name(n))
        .collect();
    let mut statuses: Vec<Status> = paths
        .iter()
        .zip(names)
        .map(|(path, name)| match name {
            name if *name == file_name(path) => Status::Unchanged,
            name if !is_valid(name) => Status::Invalid,
            _ => Status::Ok,
        })
        .collect();

    // An item that turns out not to move keeps its old name occupied, which
    // can block others in turn, so repeat until nothing changes.
    loop {
        // Where every item ends up if the plan goes ahead.
        let mut finals: HashMap<String, usize> = HashMap::new();
        for (index, status) in statuses.iter().enumerate() {
            let end = if *status == Status::Ok {
                &targets[index]
            } else {
                &paths[index]
            };
            *finals.entry(key(end)).or_default() += 1;
        }
        let moving: HashSet<String> = (0..paths.len())
            .filter(|&index| statuses[index] == Status::Ok)
            .map(|index| key(&paths[index]))
            .collect();
        let mut changed = false;
        for index in 0..paths.len() {
            if statuses[index] != Status::Ok {
                continue;
            }
            let target = key(&targets[index]);
            let taken_on_disk = targets[index].exists()
                && target != key(&paths[index])
                && !moving.contains(&target);
            if finals[&target] > 1 {
                statuses[index] = Status::Duplicate;
                changed = true;
            } else if taken_on_disk {
                statuses[index] = Status::Exists;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    Ok((0..paths.len())
        .map(|index| PlanItem {
            old: file_name(&paths[index]),
            new: names[index].clone(),
            status: statuses[index],
        })
        .collect())
}

/// Whether `to` is taken by something other than `from` itself (a rename
/// that only changes letter case targets its own file).
fn occupied(from: &Path, to: &Path) -> bool {
    to.exists() && key(to) != key(from)
}

/// Perform renames in the given order without ever overwriting a file.
/// Returns the renames that were made, in order, and the failures.
fn perform(moves: &[(PathBuf, PathBuf)]) -> (Journal, Vec<String>) {
    let mut journal = Journal::new();
    let mut errors = Vec::new();
    // An item whose target is still held by another item of the batch (a swap
    // or a chain) steps aside to a temporary name until the target is free.
    let mut parked = Vec::new();
    for (index, (from, to)) in moves.iter().enumerate() {
        let park = occupied(from, to);
        let step = if park {
            from.with_file_name(format!(".knackpad-{}-{index}.tmp", std::process::id()))
        } else {
            to.clone()
        };
        match std::fs::rename(from, &step) {
            Ok(()) if park => parked.push((step, from, to)),
            Ok(()) => journal.push((from.clone(), to.clone())),
            Err(error) => errors.push(format!("{}: {error}", file_name(from))),
        }
    }
    for (step, from, to) in parked {
        let moved = if to.exists() {
            Err(t("rename.taken"))
        } else {
            std::fs::rename(&step, to).map_err(|error| error.to_string())
        };
        match moved {
            Ok(()) => journal.push((from.clone(), to.clone())),
            Err(error) => {
                let _ = std::fs::rename(&step, from);
                errors.push(format!("{}: {error}", file_name(from)));
            }
        }
    }
    (journal, errors)
}

/// Rename every item the plan marks `Ok`. Returns the renames that were made,
/// in order, so they can be undone.
pub fn execute(paths: &[PathBuf], names: &[String]) -> Result<(Report, Journal), String> {
    let plan = plan(paths, names)?;
    let mut order: Vec<usize> = (0..paths.len())
        .filter(|&i| plan[i].status == Status::Ok)
        .collect();
    // Children before their parent folders, so no path goes stale mid-batch.
    order.sort_by_key(|&index| std::cmp::Reverse(paths[index].components().count()));
    let moves: Vec<(PathBuf, PathBuf)> = order
        .into_iter()
        .map(|index| {
            (
                paths[index].clone(),
                paths[index].with_file_name(&names[index]),
            )
        })
        .collect();

    let (journal, errors) = perform(&moves);
    let report = Report {
        renamed: journal.len(),
        skipped: plan
            .iter()
            .filter(|item| !matches!(item.status, Status::Ok | Status::Unchanged))
            .count(),
        errors,
    };
    Ok((report, journal))
}

/// Reverse a journal. Returns how many renames were undone.
pub fn undo(journal: &Journal) -> usize {
    let moves: Vec<(PathBuf, PathBuf)> = journal
        .iter()
        .rev()
        .map(|(from, to)| (to.clone(), from.clone()))
        .collect();
    perform(&moves).0.len()
}

/// Follow renames so paths keep pointing at the same files; a renamed folder
/// also moves everything below it.
fn remap<'a>(paths: &mut [PathBuf], renames: impl Iterator<Item = (&'a PathBuf, &'a PathBuf)>) {
    for (from, to) in renames {
        for path in paths.iter_mut() {
            if let Ok(rest) = path.strip_prefix(from) {
                *path = if rest.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(rest)
                };
            }
        }
    }
}

fn journal_path() -> PathBuf {
    config::path().with_file_name("rename-undo.json")
}

#[tauri::command]
pub fn rename_items(window: WebviewWindow, inputs: State<Inputs>) -> Vec<Item> {
    inputs
        .get(window.label())
        .iter()
        .map(|path| {
            let metadata = std::fs::metadata(path).ok();
            Item {
                name: file_name(path),
                is_dir: metadata.as_ref().is_some_and(|m| m.is_dir()),
                modified: metadata
                    .and_then(|m| m.modified().ok())
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |since| since.as_millis() as u64),
            }
        })
        .collect()
}

#[tauri::command]
pub fn rename_plan(
    window: WebviewWindow,
    inputs: State<Inputs>,
    names: Vec<String>,
) -> Result<Vec<PlanItem>, String> {
    plan(&inputs.get(window.label()), &names)
}

#[tauri::command]
pub fn rename_apply(
    window: WebviewWindow,
    inputs: State<Inputs>,
    names: Vec<String>,
) -> Result<Report, String> {
    let mut paths = inputs.get(window.label());
    let (report, journal) = execute(&paths, &names)?;
    if !journal.is_empty() {
        let text = serde_json::to_string(&journal).map_err(|e| e.to_string())?;
        std::fs::write(journal_path(), text).map_err(|e| e.to_string())?;
        remap(&mut paths, journal.iter().map(|(from, to)| (from, to)));
        inputs.set(window.label(), paths);
    }
    Ok(report)
}

#[tauri::command]
pub fn rename_can_undo() -> bool {
    journal_path().exists()
}

/// Undo the most recent batch (from any window). Returns how many renames
/// were reverted.
#[tauri::command]
pub fn rename_undo(window: WebviewWindow, inputs: State<Inputs>) -> Result<usize, String> {
    let text = std::fs::read_to_string(journal_path()).map_err(|_| t("rename.nothing"))?;
    let journal: Journal = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let undone = undo(&journal);
    let _ = std::fs::remove_file(journal_path());
    let mut paths = inputs.get(window.label());
    remap(
        &mut paths,
        journal.iter().rev().map(|(from, to)| (to, from)),
    );
    inputs.set(window.label(), paths);
    Ok(undone)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory holding the given (relative) files.
    fn fixture(test: &str, files: &[&str]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("knackpad-rename-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, file).unwrap();
        }
        dir
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    fn statuses(paths: &[PathBuf], list: &[&str]) -> Vec<Status> {
        plan(paths, &names(list))
            .unwrap()
            .iter()
            .map(|item| item.status)
            .collect()
    }

    #[test]
    fn plan_classifies_every_line() {
        let dir = fixture(
            "plan",
            &["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "other.txt"],
        );
        let paths: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]
            .iter()
            .map(|f| dir.join(f))
            .collect();
        assert_eq!(
            statuses(
                &paths,
                &["a.txt", "new.txt", "x?.txt", "same.txt", "same.txt"]
            ),
            [
                Status::Unchanged,
                Status::Ok,
                Status::Invalid,
                Status::Duplicate,
                Status::Duplicate
            ]
        );
        // Taken by a file outside the batch, and by an item that stays put.
        assert_eq!(
            statuses(&paths, &["other.txt", "a.txt", "c.txt", "d.txt", "e.txt"])[..2],
            [Status::Exists, Status::Duplicate]
        );
        assert!(plan(&paths, &names(&["only one line"])).is_err());
    }

    #[test]
    fn execute_renames_and_undo_restores() {
        let dir = fixture("undo", &["a.txt", "b.txt", "keep.txt"]);
        let paths = vec![dir.join("a.txt"), dir.join("b.txt"), dir.join("keep.txt")];
        let (report, journal) =
            execute(&paths, &names(&["1.txt", "keep.txt", "keep.txt"])).unwrap();
        assert_eq!(
            (report.renamed, report.skipped, report.errors.len()),
            (1, 1, 0)
        );
        assert!(dir.join("1.txt").exists() && dir.join("b.txt").exists());

        assert_eq!(undo(&journal), 1);
        assert!(dir.join("a.txt").exists() && !dir.join("1.txt").exists());
    }

    #[test]
    fn swapped_names_end_up_exchanged() {
        let dir = fixture("swap", &["a.txt", "b.txt"]);
        let paths = vec![dir.join("a.txt"), dir.join("b.txt")];
        let (report, journal) = execute(&paths, &names(&["b.txt", "a.txt"])).unwrap();
        assert_eq!((report.renamed, report.errors.len()), (2, 0));
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "b.txt");
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "a.txt");

        assert_eq!(undo(&journal), 2);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a.txt");
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "b.txt");
    }

    #[test]
    fn undo_never_overwrites_a_file_that_took_the_old_name() {
        let dir = fixture("no-overwrite", &["a.txt"]);
        let (_, journal) = execute(&[dir.join("a.txt")], &names(&["b.txt"])).unwrap();
        std::fs::write(dir.join("a.txt"), "newcomer").unwrap();

        assert_eq!(undo(&journal), 0);
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "newcomer"
        );
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "a.txt");
    }

    #[test]
    fn folder_and_its_child_rename_together() {
        let dir = fixture("nested", &["album/song.mp3"]);
        let mut paths = vec![dir.join("album"), dir.join("album/song.mp3")];
        let (report, journal) = execute(&paths, &names(&["Album 2026", "01 song.mp3"])).unwrap();
        assert_eq!((report.renamed, report.errors.len()), (2, 0));
        assert!(dir.join("Album 2026/01 song.mp3").exists());

        remap(&mut paths, journal.iter().map(|(from, to)| (from, to)));
        assert_eq!(
            paths,
            [dir.join("Album 2026"), dir.join("Album 2026/01 song.mp3")]
        );

        assert_eq!(undo(&journal), 2);
        assert!(dir.join("album/song.mp3").exists());
    }

    #[test]
    fn case_only_change_is_a_rename() {
        let dir = fixture("case", &["readme.md"]);
        let paths = vec![dir.join("readme.md")];
        assert_eq!(statuses(&paths, &["README.md"]), [Status::Ok]);
        let (report, _) = execute(&paths, &names(&["README.md"])).unwrap();
        assert_eq!(report.renamed, 1);
        let listed: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| file_name(&e.unwrap().path()))
            .collect();
        assert_eq!(listed, ["README.md"]);
    }
}
