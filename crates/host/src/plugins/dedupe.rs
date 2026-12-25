//! Duplicate file finder: files are duplicates when their contents are
//! byte-for-byte identical. Removal goes to the Recycle Bin only.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, UNIX_EPOCH};

use serde::Serialize;
use tauri::{Emitter, State, WebviewWindow};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
    SHFileOperationW,
};
use windows::core::PCWSTR;

use super::Inputs;
use crate::i18n::{t, tf};

/// Files larger than this are first compared by a hash of their beginning.
const QUICK_BYTES: u64 = 64 * 1024;

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Entry {
    path: String,
    /// Milliseconds since the Unix epoch.
    modified: u64,
}

/// Files with identical content, oldest first.
#[derive(Serialize, Clone, Debug)]
pub struct Group {
    size: u64,
    files: Vec<Entry>,
}

#[derive(Serialize, Clone)]
pub struct Progress {
    phase: &'static str,
    done: usize,
    total: usize,
}

/// The latest scan of each window, keyed by window label. Only files listed
/// here may be sent to the Recycle Bin.
#[derive(Default)]
pub struct Scans(pub Mutex<HashMap<String, Vec<Group>>>);

struct Candidate {
    path: PathBuf,
    size: u64,
    modified: u64,
}

fn modified_ms(metadata: &std::fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_millis() as u64)
}

/// Every non-empty regular file under the roots. Links are not followed.
fn collect(roots: &[PathBuf]) -> Vec<Candidate> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let mut pending: Vec<PathBuf> = roots.to_vec();
    while let Some(path) = pending.pop() {
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                pending.extend(entries.flatten().map(|entry| entry.path()));
            }
        } else if metadata.is_file() && metadata.len() > 0 && seen.insert(path.clone()) {
            found.push(Candidate {
                size: metadata.len(),
                modified: modified_ms(&metadata),
                path,
            });
        }
    }
    found
}

fn hash(path: &Path, limit: Option<u64>) -> std::io::Result<blake3::Hash> {
    let file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    match limit {
        Some(limit) => hasher.update_reader(file.take(limit))?,
        None => hasher.update_reader(file)?,
    };
    Ok(hasher.finalize())
}

/// The volume and file number of a file that has several names (hard links).
/// Removing one of those names frees no space.
fn hard_link_id(path: &str) -> Option<(u32, u32, u32)> {
    let file = File::open(path).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    (info.nNumberOfLinks > 1).then_some((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

/// Split groups into sub-groups of equal key, dropping singletons and files
/// whose key cannot be computed (e.g. unreadable).
fn refine<K: std::hash::Hash + Eq>(
    groups: Vec<Vec<usize>>,
    phase: &'static str,
    progress: &mut dyn FnMut(Progress),
    mut key: impl FnMut(usize) -> Option<K>,
) -> Vec<Vec<usize>> {
    let total = groups.iter().map(Vec::len).sum();
    let mut done = 0;
    let mut refined = Vec::new();
    for group in groups {
        let mut by_key: HashMap<K, Vec<usize>> = HashMap::new();
        for index in group {
            if let Some(key) = key(index) {
                by_key.entry(key).or_default().push(index);
            }
            done += 1;
            progress(Progress { phase, done, total });
        }
        refined.extend(by_key.into_values().filter(|group| group.len() > 1));
    }
    refined
}

pub fn find_duplicates(roots: &[PathBuf], progress: &mut dyn FnMut(Progress)) -> Vec<Group> {
    progress(Progress {
        phase: "list",
        done: 0,
        total: 0,
    });
    let files = collect(roots);
    let all = vec![(0..files.len()).collect()];
    let same_size = refine(all, "list", &mut |_| {}, |index| Some(files[index].size));
    let same_start = refine(same_size, "quick", &mut *progress, |index| {
        hash(&files[index].path, Some(QUICK_BYTES)).ok()
    });
    let identical = refine(same_start, "full", &mut *progress, |index| {
        // Small files were already compared in full by the quick pass.
        if files[index].size <= QUICK_BYTES {
            return Some(None);
        }
        hash(&files[index].path, None).ok().map(Some)
    });

    let mut groups: Vec<Group> = identical
        .into_iter()
        .map(|group| {
            let mut entries: Vec<Entry> = group
                .iter()
                .map(|&index| Entry {
                    path: files[index].path.to_string_lossy().into_owned(),
                    modified: files[index].modified,
                })
                .collect();
            entries.sort_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
            // Names of the same file on disk count as one copy.
            let mut links = HashSet::new();
            entries.retain(|entry| hard_link_id(&entry.path).is_none_or(|id| links.insert(id)));
            Group {
                size: files[group[0]].size,
                files: entries,
            }
        })
        .filter(|group| group.files.len() > 1)
        .collect();
    // Most reclaimable space first.
    groups.sort_by_key(|group| std::cmp::Reverse(group.size * (group.files.len() as u64 - 1)));
    groups
}

/// Refuse anything that was not found by the scan, has changed since then, or
/// would not leave an unchanged copy behind.
fn check_trash(groups: &[Group], paths: &[String]) -> Result<(), String> {
    let doomed: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let unchanged = |file: &Entry, size: u64| {
        std::fs::metadata(&file.path)
            .is_ok_and(|m| m.len() == size && modified_ms(&m) == file.modified)
    };
    let mut known = 0;
    for group in groups {
        let (hits, kept): (Vec<&Entry>, Vec<&Entry>) = group
            .files
            .iter()
            .partition(|file| doomed.contains(file.path.as_str()));
        if hits.is_empty() {
            continue;
        }
        if kept.is_empty() {
            return Err(tf("dedupe.allCopies", &[("path", &group.files[0].path)]));
        }
        for file in &hits {
            if !unchanged(file, group.size) {
                return Err(tf("dedupe.changed", &[("path", &file.path)]));
            }
        }
        if !kept.iter().any(|file| unchanged(file, group.size)) {
            return Err(tf("dedupe.keptChanged", &[("path", &kept[0].path)]));
        }
        known += hits.len();
    }
    if known != doomed.len() {
        return Err(t("dedupe.notScanned"));
    }
    Ok(())
}

pub fn recycle(paths: &[String]) -> Result<(), String> {
    // A double-null-terminated list of null-terminated paths.
    let mut list: Vec<u16> = paths
        .iter()
        .flat_map(|path| path.encode_utf16().chain(std::iter::once(0)))
        .collect();
    list.push(0);
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(list.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16,
        ..Default::default()
    };
    match unsafe { SHFileOperationW(&mut operation) } {
        0 => Ok(()),
        code => Err(tf("dedupe.trashFailed", &[("code", &code)])),
    }
}

/// Drop removed files from the groups, and groups left with a single file.
fn without(groups: &[Group], removed: &[String]) -> Vec<Group> {
    let removed: HashSet<&str> = removed.iter().map(String::as_str).collect();
    groups
        .iter()
        .map(|group| Group {
            size: group.size,
            files: group
                .files
                .iter()
                .filter(|file| !removed.contains(file.path.as_str()))
                .cloned()
                .collect(),
        })
        .filter(|group| group.files.len() > 1)
        .collect()
}

#[tauri::command]
pub fn dedupe_roots(window: WebviewWindow, inputs: State<Inputs>) -> Vec<String> {
    inputs
        .get(window.label())
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

#[tauri::command(async)]
pub fn dedupe_scan(
    window: WebviewWindow,
    inputs: State<Inputs>,
    scans: State<Scans>,
) -> Vec<Group> {
    let label = window.label().to_string();
    let mut last_emit = Instant::now();
    let groups = find_duplicates(&inputs.get(&label), &mut |progress| {
        if last_emit.elapsed().as_millis() >= 100 || progress.done == progress.total {
            last_emit = Instant::now();
            let _ = window.emit_to(label.as_str(), "dedupe-progress", progress);
        }
    });
    scans.0.lock().unwrap().insert(label, groups.clone());
    groups
}

/// Move files to the Recycle Bin. Returns the groups that still have
/// duplicates.
#[tauri::command(async)]
pub fn dedupe_trash(
    window: WebviewWindow,
    scans: State<Scans>,
    paths: Vec<String>,
) -> Result<Vec<Group>, String> {
    let groups = scans
        .0
        .lock()
        .unwrap()
        .get(window.label())
        .cloned()
        .unwrap_or_default();
    check_trash(&groups, &paths)?;
    recycle(&paths)?;
    let remaining = without(&groups, &paths);
    scans
        .0
        .lock()
        .unwrap()
        .insert(window.label().to_string(), remaining.clone());
    Ok(remaining)
}

/// Show a file in File Explorer.
#[tauri::command]
pub fn dedupe_reveal(path: String) {
    let _ = std::process::Command::new("explorer.exe")
        .arg(format!("/select,{path}"))
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(test: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("knackpad-dedupe-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (file, content) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, content).unwrap();
        }
        dir
    }

    fn names(group: &Group) -> Vec<String> {
        let mut names: Vec<String> = group
            .files
            .iter()
            .map(|file| {
                Path::new(&file.path)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn finds_identical_files_across_folders() {
        let big = vec![7u8; 200_000];
        let mut big_other_end = big.clone();
        *big_other_end.last_mut().unwrap() = 8;
        let dir = fixture(
            "find",
            &[
                ("a/photo.jpg", b"same bytes"),
                ("b/copy.jpg", b"same bytes"),
                ("b/deep/again.jpg", b"same bytes"),
                ("a/same-size.jpg", b"SAME BYTES"),
                ("a/unique.txt", b"only one"),
                ("a/empty1", b""),
                ("a/empty2", b""),
                ("big1.bin", &big),
                ("big2.bin", &big),
                ("big-differs-at-end.bin", &big_other_end),
            ],
        );
        let groups = find_duplicates(&[dir.clone(), dir.join("a")], &mut |_| {});
        assert_eq!(groups.len(), 2);
        // Sorted by reclaimable space: the 200 KB pair first.
        assert_eq!(names(&groups[0]), ["big1.bin", "big2.bin"]);
        assert_eq!(names(&groups[1]), ["again.jpg", "copy.jpg", "photo.jpg"]);
        assert_eq!(groups[1].size, 10);
    }

    #[test]
    fn trash_guard_keeps_one_copy_and_rejects_strangers() {
        let dir = fixture(
            "guard",
            &[("1.txt", b"dup"), ("2.txt", b"dup"), ("3.txt", b"other")],
        );
        let groups = find_duplicates(&[dir.clone()], &mut |_| {});
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();

        assert!(check_trash(&groups, &[path("2.txt")]).is_ok());
        assert!(check_trash(&groups, &[path("1.txt"), path("2.txt")]).is_err());
        assert!(check_trash(&groups, &[path("3.txt")]).is_err());

        std::fs::write(dir.join("2.txt"), b"changed after the scan").unwrap();
        assert!(check_trash(&groups, &[path("2.txt")]).is_err());

        let remaining = without(&groups, &[path("2.txt")]);
        assert!(remaining.is_empty());
    }

    #[test]
    fn trash_guard_requires_an_unchanged_copy_to_stay() {
        let dir = fixture(
            "kept",
            &[("1.txt", b"dup"), ("2.txt", b"dup"), ("3.txt", b"dup")],
        );
        let groups = find_duplicates(&[dir.clone()], &mut |_| {});
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();

        std::fs::remove_file(dir.join("1.txt")).unwrap();
        assert!(check_trash(&groups, &[path("2.txt")]).is_ok());
        assert!(check_trash(&groups, &[path("2.txt"), path("3.txt")]).is_err());
        std::fs::write(dir.join("1.txt"), b"something else").unwrap();
        assert!(check_trash(&groups, &[path("2.txt"), path("3.txt")]).is_err());
    }

    #[test]
    fn hard_links_count_as_one_copy() {
        let dir = fixture("links", &[("1.txt", b"linked"), ("3.txt", b"other")]);
        std::fs::hard_link(dir.join("1.txt"), dir.join("2.txt")).unwrap();
        assert!(find_duplicates(&[dir.clone()], &mut |_| {}).is_empty());

        std::fs::write(dir.join("copy.txt"), b"linked").unwrap();
        let groups = find_duplicates(&[dir], &mut |_| {});
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files.len(), 2);
    }

    /// Puts a file in the real Recycle Bin, so it only runs on request:
    /// `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn recycle_moves_files_out_of_the_folder() {
        let dir = fixture("recycle", &[("gone.txt", b"bye"), ("stay.txt", b"hi")]);
        recycle(&[dir.join("gone.txt").to_string_lossy().into_owned()]).unwrap();
        assert!(!dir.join("gone.txt").exists() && dir.join("stay.txt").exists());
    }
}
