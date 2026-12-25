//! The stored clipboard history: texts in SQLite, images as PNG files.
//!
//! Items live in a folder named by its path (`Common/Snippets`). The empty path
//! is the history itself; only that one is limited in size.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{ImageFormat, RgbaImage};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::i18n::{t, tf};

/// Images may take this much space before the oldest are dropped.
const MAX_IMAGE_BYTES: i64 = 500 * 1024 * 1024;
/// Longest side of the pictures shown in the list.
const THUMB: u32 = 240;
/// Characters of a text sent along with the list.
const EXCERPT: usize = 200;
const PAGE: usize = 200;
/// How many removed items can be brought back.
const MAX_REMOVED: usize = 20;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Image,
}

#[derive(Serialize, Debug)]
pub struct Item {
    pub id: i64,
    pub folder: String,
    pub kind: Kind,
    /// The beginning of a text; empty for images.
    pub excerpt: String,
    pub width: u32,
    pub height: u32,
    /// Size of the text or of the PNG file.
    pub bytes: i64,
    /// When it was last copied, in milliseconds since the Unix epoch.
    pub used: i64,
    pub pinned: bool,
}

pub enum Content {
    Text(String),
    /// Path of the PNG file.
    Image(PathBuf),
}

/// Where a folder goes, seen from another one.
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Above,
    Below,
    Inside,
}

pub enum Imported {
    Text(String),
    Image(RgbaImage),
}

/// A removed item. Only kept in memory, so that removing really removes.
struct Removed {
    id: i64,
    folder: String,
    hash: Vec<u8>,
    text: Option<String>,
    file: Option<String>,
    width: u32,
    height: u32,
    bytes: i64,
    used: i64,
    pinned: bool,
    position: i64,
    /// Contents of the picture and its thumbnail.
    files: Vec<(PathBuf, Vec<u8>)>,
}

pub struct History {
    db: Connection,
    images: PathBuf,
    thumbs: PathBuf,
    removed: RefCell<Vec<Removed>>,
}

type Result<T> = std::result::Result<T, String>;

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// Readable, because it is the name a picture gets when pasted as a file.
fn image_name(hash: &blake3::Hash) -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "clip-{:04}{:02}{:02}-{:02}{:02}{:02}-{}.png",
        t.wYear,
        t.wMonth,
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        &hash.to_hex()[..6]
    )
}

/// The identity of a picture, and the picture ready to be stored.
fn normalise(mut image: RgbaImage) -> (blake3::Hash, RgbaImage) {
    // Many programs leave the alpha channel empty when they mean opaque.
    if image.pixels().all(|pixel| pixel[3] == 0) {
        image.pixels_mut().for_each(|pixel| pixel[3] = 255);
    }
    let mut hasher = blake3::Hasher::new();
    hasher
        .update(&image.width().to_le_bytes())
        .update(image.as_raw());
    (hasher.finalize(), image)
}

impl History {
    pub fn open(dir: &Path) -> Result<Self> {
        let (images, thumbs) = (dir.join("images"), dir.join("thumbs"));
        std::fs::create_dir_all(&images).map_err(text)?;
        std::fs::create_dir_all(&thumbs).map_err(text)?;
        let db = Connection::open(dir.join("history.db")).map_err(text)?;
        // An import may be writing from another process.
        db.busy_timeout(Duration::from_secs(5)).map_err(text)?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS items (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 folder TEXT NOT NULL DEFAULT '',
                 hash BLOB NOT NULL,
                 text TEXT,
                 file TEXT,
                 width INTEGER NOT NULL DEFAULT 0,
                 height INTEGER NOT NULL DEFAULT 0,
                 bytes INTEGER NOT NULL,
                 used INTEGER NOT NULL,
                 pinned INTEGER NOT NULL DEFAULT 0,
                 UNIQUE (folder, hash)
             );
             CREATE TABLE IF NOT EXISTS folders (
                 position INTEGER PRIMARY KEY AUTOINCREMENT,
                 path TEXT NOT NULL UNIQUE
             );
             CREATE INDEX IF NOT EXISTS items_used ON items (used);",
        )
        .map_err(text)?;
        // The place in the list, highest on top. The user can change it.
        let ordered = db
            .prepare("SELECT 1 FROM pragma_table_info('items') WHERE name = 'position'")
            .and_then(|mut statement| statement.exists([]))
            .map_err(text)?;
        if !ordered {
            db.execute_batch(
                "BEGIN;
                 ALTER TABLE items ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
                 UPDATE items SET position = used;
                 COMMIT;",
            )
            .map_err(text)?;
        }
        Ok(Self {
            db,
            images,
            thumbs,
            removed: RefCell::default(),
        })
    }

    /// Move an item of the history that is copied again to the top. False when
    /// it is new.
    fn touch(&self, hash: &blake3::Hash) -> Result<bool> {
        self.db
            .execute(
                "UPDATE items SET used = ?1, position = max(?1, (SELECT max(position) + 1 FROM items))
                 WHERE folder = '' AND hash = ?2",
                params![now(), hash.as_bytes()],
            )
            .map(|changed| changed > 0)
            .map_err(text)
    }

    pub fn add_text(&self, content: &str) -> Result<()> {
        let hash = blake3::hash(content.as_bytes());
        if self.touch(&hash)? {
            return Ok(());
        }
        self.db
            .execute(
                "INSERT INTO items (hash, text, bytes, used, position)
                 VALUES (?1, ?2, ?3, ?4, max(?4, (SELECT ifnull(max(position), 0) + 1 FROM items)))",
                params![hash.as_bytes(), content, content.len() as i64, now()],
            )
            .map(|_| ())
            .map_err(text)
    }

    pub fn add_image(&self, image: RgbaImage) -> Result<()> {
        let (hash, image) = normalise(image);
        if self.touch(&hash)? {
            return Ok(());
        }
        let (name, bytes) = self.save_image(&hash, &image)?;
        self.db
            .execute(
                "INSERT INTO items (hash, file, width, height, bytes, used, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6,
                         max(?6, (SELECT ifnull(max(position), 0) + 1 FROM items)))",
                params![
                    hash.as_bytes(),
                    name,
                    image.width(),
                    image.height(),
                    bytes,
                    now()
                ],
            )
            .map(|_| ())
            .map_err(text)
    }

    /// Write the picture and its thumbnail. Returns the file name and size.
    fn save_image(&self, hash: &blake3::Hash, image: &RgbaImage) -> Result<(String, i64)> {
        let name = image_name(hash);
        let file = self.images.join(&name);
        image
            .save_with_format(&file, ImageFormat::Png)
            .map_err(text)?;
        let (width, height) = image.dimensions();
        let scale = (THUMB as f32 / width.max(height) as f32).min(1.0);
        let side = |length: u32| ((length as f32 * scale) as u32).max(1);
        image::imageops::thumbnail(image, side(width), side(height))
            .save_with_format(self.thumbs.join(&name), ImageFormat::Png)
            .map_err(text)?;
        let bytes = std::fs::metadata(&file).map_err(text)?.len() as i64;
        Ok((name, bytes))
    }

    /// Items of a folder and the folders below it: pinned ones first, then by
    /// their place. A query only matches texts.
    pub fn list(&self, folder: &str, query: &str, kind: Option<Kind>) -> Result<Vec<Item>> {
        let item = |row: &Row| {
            Ok(Item {
                id: row.get(0)?,
                kind: if row.get(1)? { Kind::Image } else { Kind::Text },
                excerpt: row.get(2)?,
                width: row.get(3)?,
                height: row.get(4)?,
                bytes: row.get(5)?,
                used: row.get(6)?,
                pinned: row.get(7)?,
                folder: row.get(8)?,
            })
        };
        let mut statement = self
            .db
            .prepare_cached(
                "SELECT id, file IS NOT NULL, ifnull(substr(text, 1, ?1), ''), width, height,
                        bytes, used, pinned, folder
                 FROM items
                 WHERE (?2 = '' OR instr(lower(text), lower(?2)) > 0)
                   AND (?3 IS NULL OR (file IS NOT NULL) = ?3)
                   AND (folder = ?5 OR (?5 != '' AND substr(folder, 1, length(?5) + 1) = ?5 || '/'))
                 ORDER BY pinned DESC, folder, position DESC LIMIT ?4",
            )
            .map_err(text)?;
        let images = kind.map(|kind| kind == Kind::Image);
        statement
            .query_map(
                params![EXCERPT as i64, query, images, PAGE as i64, folder],
                item,
            )
            .and_then(Iterator::collect)
            .map_err(text)
    }

    pub fn content(&self, id: i64) -> Result<Content> {
        self.db
            .query_row("SELECT text, file FROM items WHERE id = ?1", [id], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            })
            .optional()
            .map_err(text)?
            .and_then(|(content, file)| {
                content
                    .map(Content::Text)
                    .or(file.map(|file| Content::Image(self.images.join(file))))
            })
            .ok_or_else(|| t("history.gone"))
    }

    /// The PNG file of an image, or its small version for the list.
    pub fn image_file(&self, id: i64, thumb: bool) -> Option<PathBuf> {
        match self.content(id).ok()? {
            Content::Image(path) if thumb => Some(self.thumbs.join(path.file_name()?)),
            Content::Image(path) => Some(path),
            Content::Text(_) => None,
        }
    }

    pub fn pin(&self, id: i64, pinned: bool) -> Result<()> {
        self.db
            .execute(
                "UPDATE items SET pinned = ?1 WHERE id = ?2",
                params![pinned, id],
            )
            .map(|_| ())
            .map_err(text)
    }

    /// Add a text written by the user on top of a folder. Returns its id.
    pub fn new_text(&self, folder: &str, content: &str) -> Result<i64> {
        self.check_text(folder, content, 0)?;
        self.db
            .execute(
                "INSERT INTO items (folder, hash, text, bytes, used, position)
                 VALUES (?1, ?2, ?3, ?4, ?5,
                         max(?5, (SELECT ifnull(max(position), 0) + 1 FROM items)))",
                params![
                    folder,
                    blake3::hash(content.as_bytes()).as_bytes(),
                    content,
                    content.len() as i64,
                    now()
                ],
            )
            .map_err(text)?;
        Ok(self.db.last_insert_rowid())
    }

    /// Change a text; it keeps its place.
    pub fn set_text(&self, id: i64, content: &str) -> Result<()> {
        let folder: String = self
            .db
            .query_row(
                "SELECT folder FROM items WHERE id = ?1 AND file IS NULL",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(text)?
            .ok_or_else(|| t("history.gone"))?;
        self.check_text(&folder, content, id)?;
        self.db
            .execute(
                "UPDATE items SET hash = ?2, text = ?3, bytes = ?4 WHERE id = ?1",
                params![
                    id,
                    blake3::hash(content.as_bytes()).as_bytes(),
                    content,
                    content.len() as i64
                ],
            )
            .map(|_| ())
            .map_err(text)
    }

    /// Whether `content` may be the text of item `id` in `folder`.
    fn check_text(&self, folder: &str, content: &str, id: i64) -> Result<()> {
        if content.trim().is_empty() {
            return Err(t("history.emptyText"));
        }
        let known: bool = self
            .db
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM items WHERE folder = ?1 AND hash = ?2 AND id != ?3)",
                params![folder, blake3::hash(content.as_bytes()).as_bytes(), id],
                |row| row.get(0),
            )
            .map_err(text)?;
        if known {
            Err(t("history.known"))
        } else {
            Ok(())
        }
    }

    /// Remove an item in a way that `restore` can undo.
    pub fn take_out(&self, id: i64) -> Result<()> {
        let mut item = self
            .db
            .query_row(
                "SELECT folder, hash, text, file, width, height, bytes, used, pinned,
                        position
                 FROM items WHERE id = ?1",
                [id],
                |row| {
                    Ok(Removed {
                        id,
                        folder: row.get(0)?,
                        hash: row.get(1)?,
                        text: row.get(2)?,
                        file: row.get(3)?,
                        width: row.get(4)?,
                        height: row.get(5)?,
                        bytes: row.get(6)?,
                        used: row.get(7)?,
                        pinned: row.get(8)?,
                        position: row.get(9)?,
                        files: Vec::new(),
                    })
                },
            )
            .map_err(text)?;
        if let Some(name) = &item.file {
            item.files = [self.images.join(name), self.thumbs.join(name)]
                .into_iter()
                .filter_map(|path| std::fs::read(&path).ok().map(|bytes| (path, bytes)))
                .collect();
        }
        self.remove(id)?;
        let mut removed = self.removed.borrow_mut();
        if removed.len() == MAX_REMOVED {
            removed.remove(0);
        }
        removed.push(item);
        Ok(())
    }

    /// Bring back what was taken out last. Returns its id and folder.
    pub fn restore(&self) -> Result<Option<(i64, String)>> {
        let Some(item) = self.removed.borrow_mut().pop() else {
            return Ok(None);
        };
        if !item.folder.is_empty() {
            self.add_folder(&item.folder)?;
        }
        // The same content may have been copied again in the meantime.
        let known: Option<i64> = self
            .db
            .query_row(
                "SELECT id FROM items WHERE folder = ?1 AND hash = ?2",
                params![item.folder, item.hash],
                |row| row.get(0),
            )
            .optional()
            .map_err(text)?;
        if let Some(id) = known {
            return Ok(Some((id, item.folder)));
        }
        for (path, bytes) in &item.files {
            std::fs::write(path, bytes).map_err(text)?;
        }
        self.db
            .execute(
                "INSERT INTO items
                     (id, folder, hash, text, file, width, height, bytes, used, pinned, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    item.id,
                    item.folder,
                    item.hash,
                    item.text,
                    item.file,
                    item.width,
                    item.height,
                    item.bytes,
                    item.used,
                    item.pinned,
                    item.position
                ],
            )
            .map_err(text)?;
        Ok(Some((item.id, item.folder)))
    }

    pub fn remove(&self, id: i64) -> Result<()> {
        let file = self.image_file(id, false);
        self.db
            .execute("DELETE FROM items WHERE id = ?1", [id])
            .map_err(text)?;
        if let Some(name) = file.as_deref().and_then(Path::file_name) {
            // The same picture may also be in another folder.
            let shared: bool = self
                .db
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM items WHERE file = ?1)",
                    [name.to_string_lossy()],
                    |row| row.get(0),
                )
                .map_err(text)?;
            if shared {
                return Ok(());
            }
            let _ = std::fs::remove_file(self.images.join(name));
            let _ = std::fs::remove_file(self.thumbs.join(name));
        }
        Ok(())
    }

    fn remove_all(&self, ids: Vec<i64>) -> Result<()> {
        ids.into_iter().try_for_each(|id| self.remove(id))
    }

    /// Remove everything from the history that is not pinned.
    pub fn clear(&self) -> Result<()> {
        let ids = self.unpinned()?.into_iter().map(|(id, _)| id).collect();
        self.remove_all(ids)
    }

    /// Ids and image sizes of what is not pinned in the history, top first.
    fn unpinned(&self) -> Result<Vec<(i64, i64)>> {
        self.db
            .prepare_cached(
                "SELECT id, iif(file IS NULL, 0, bytes) FROM items
                 WHERE folder = '' AND NOT pinned ORDER BY position DESC",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            })
            .map_err(text)
    }

    /// Drop the lowest items beyond the limits. Pinned ones always stay.
    pub fn prune(&self, max_items: usize) -> Result<()> {
        let mut image_bytes = 0;
        let ids = self
            .unpinned()?
            .into_iter()
            .enumerate()
            .filter(|(index, (_, bytes))| {
                image_bytes += bytes;
                *index >= max_items || (*bytes > 0 && image_bytes > MAX_IMAGE_BYTES)
            })
            .map(|(_, (id, _))| id)
            .collect();
        self.remove_all(ids)
    }

    /// Paths of all folders, in the order they were made.
    pub fn folders(&self) -> Result<Vec<String>> {
        self.db
            .prepare_cached("SELECT path FROM folders ORDER BY position")
            .and_then(|mut statement| statement.query_map([], |row| row.get(0))?.collect())
            .map_err(text)
    }

    /// Make a folder, and those above it, unless they exist. Returns its path.
    pub fn add_folder(&self, path: &str) -> Result<String> {
        let names: Vec<&str> = path.split('/').map(str::trim).collect();
        if names.contains(&"") {
            return Err(t("history.folderName"));
        }
        let mut made = String::new();
        for name in names {
            if !made.is_empty() {
                made.push('/');
            }
            made.push_str(name);
            self.db
                .execute("INSERT OR IGNORE INTO folders (path) VALUES (?1)", [&made])
                .map_err(text)?;
        }
        Ok(made)
    }

    /// Give a folder another name in the same place. Returns its new path.
    pub fn rename_folder(&self, path: &str, name: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.contains('/') {
            return Err(t("history.folderName"));
        }
        let new = match path.rsplit_once('/') {
            Some((parent, _)) => format!("{parent}/{name}"),
            None => name.to_string(),
        };
        if new != path && self.folders()?.contains(&new) {
            return Err(tf("history.folderExists", &[("name", &name)]));
        }
        let change = self.db.unchecked_transaction().map_err(text)?;
        self.change_path(path, &new)?;
        change.commit().map_err(text)?;
        Ok(new)
    }

    /// Change the path of a folder and of all folders and items below it.
    fn change_path(&self, path: &str, new: &str) -> Result<()> {
        for (table, column) in [("folders", "path"), ("items", "folder")] {
            self.db
                .execute(
                    &format!(
                        "UPDATE {table} SET {column} = ?2 || substr({column}, length(?1) + 1)
                         WHERE {column} = ?1 OR substr({column}, 1, length(?1) + 1) = ?1 || '/'"
                    ),
                    [path, new],
                )
                .map_err(text)?;
        }
        Ok(())
    }

    /// Put a folder, with everything below it, next to `target` or into it.
    /// Returns its new path.
    pub fn move_folder(&self, path: &str, target: &str, place: Place) -> Result<String> {
        let folders = self.folders()?;
        if ![path, target]
            .iter()
            .all(|path| folders.iter().any(|folder| folder == path))
        {
            return Err(t("history.folderGone"));
        }
        if target == path || target.starts_with(&format!("{path}/")) {
            return Err(t("history.intoItself"));
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        let parent = match place {
            Place::Inside => target,
            _ => target.rsplit_once('/').map_or("", |(parent, _)| parent),
        };
        let new = if parent.is_empty() {
            name.to_string()
        } else {
            format!("{parent}/{name}")
        };
        if new != path && folders.contains(&new) {
            return Err(tf("history.folderExists", &[("name", &name)]));
        }
        let change = self.db.unchecked_transaction().map_err(text)?;
        self.change_path(path, &new)?;
        // Only the order among the children of one folder matters.
        let mut folders = self.folders()?;
        folders.retain(|folder| *folder != new);
        let at = match (place, folders.iter().position(|folder| folder == target)) {
            (Place::Above, Some(at)) => at,
            (Place::Below, Some(at)) => at + 1,
            _ => folders.len(),
        };
        folders.insert(at, new.clone());
        change.execute("DELETE FROM folders", []).map_err(text)?;
        for folder in &folders {
            change
                .execute("INSERT INTO folders (path) VALUES (?1)", [folder])
                .map_err(text)?;
        }
        change.commit().map_err(text)?;
        Ok(new)
    }

    /// Remove a folder with everything in and below it.
    pub fn remove_folder(&self, path: &str) -> Result<()> {
        if path.is_empty() {
            return Err(t("history.root"));
        }
        let ids = self
            .db
            .prepare(
                "SELECT id FROM items
                 WHERE folder = ?1 OR substr(folder, 1, length(?1) + 1) = ?1 || '/'",
            )
            .and_then(|mut statement| statement.query_map([path], |row| row.get(0))?.collect())
            .map_err(text)?;
        self.remove_all(ids)?;
        self.db
            .execute(
                "DELETE FROM folders
                 WHERE path = ?1 OR substr(path, 1, length(?1) + 1) = ?1 || '/'",
                [path],
            )
            .map(|_| ())
            .map_err(text)
    }

    /// Put an item into a folder. The history keeps its own copy; between
    /// folders the item moves.
    pub fn file_into(&self, id: i64, folder: &str) -> Result<()> {
        if !self.folders()?.iter().any(|path| path == folder) {
            return Err(t("history.folderGone"));
        }
        let from: String = self
            .db
            .query_row("SELECT folder FROM items WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .map_err(text)?;
        if from == folder {
            return Ok(());
        }
        self.db
            .execute(
                "INSERT OR IGNORE INTO items (folder, hash, text, file, width, height, bytes, used, position)
                 SELECT ?2, hash, text, file, width, height, bytes, ?3,
                        max(?3, (SELECT max(position) + 1 FROM items))
                 FROM items WHERE id = ?1",
                params![id, folder, now()],
            )
            .map_err(text)?;
        if from.is_empty() {
            Ok(())
        } else {
            self.remove(id)
        }
    }

    /// Put an item right above `target`, or below it. They must be in the same
    /// folder and both pinned or both not, as these are listed apart.
    pub fn move_next_to(&self, id: i64, target: i64, below: bool) -> Result<()> {
        if id == target {
            return Ok(());
        }
        let places: Vec<(i64, i64)> = self
            .db
            .prepare_cached(
                "SELECT items.id, items.position FROM items
                 JOIN items AS other ON other.id = ?1
                 WHERE items.folder = other.folder AND items.pinned = other.pinned
                 ORDER BY items.position DESC",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([target], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            })
            .map_err(text)?;
        let mut ids: Vec<i64> = places.iter().map(|place| place.0).collect();
        let index = |ids: &[i64], id| ids.iter().position(|other| *other == id);
        let from = index(&ids, id).ok_or_else(|| t("history.otherFolder"))?;
        ids.remove(from);
        let at = index(&ids, target).ok_or_else(|| t("history.gone"))?;
        ids.insert(at + usize::from(below), id);

        // Hand out the same places in the new order, each below the one before.
        let change = self.db.unchecked_transaction().map_err(text)?;
        let mut above = i64::MAX;
        for ((old_id, place), id) in places.into_iter().zip(ids) {
            above = place.min(above - 1);
            if (id, above) != (old_id, place) {
                change
                    .execute("UPDATE items SET position = ?2 WHERE id = ?1", [id, above])
                    .map_err(text)?;
            }
        }
        change.commit().map_err(text)
    }

    /// Add items from elsewhere, first one on top, below what the folder has
    /// already. Returns how many were new.
    pub fn import(&self, folder: &str, contents: Vec<Imported>) -> Result<usize> {
        let mut position: i64 = self
            .db
            .query_row(
                "SELECT ifnull(min(position), ?2) FROM items WHERE folder = ?1",
                params![folder, now()],
                |row| row.get(0),
            )
            .map_err(text)?;
        let mut added = 0;
        for content in contents {
            position -= 1;
            added += match content {
                Imported::Text(content) => self.db.execute(
                    "INSERT OR IGNORE INTO items (folder, hash, text, bytes, used, position)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                    params![
                        folder,
                        blake3::hash(content.as_bytes()).as_bytes(),
                        content,
                        content.len() as i64,
                        position
                    ],
                ),
                Imported::Image(image) => {
                    let (hash, image) = normalise(image);
                    let known: bool = self
                        .db
                        .query_row(
                            "SELECT EXISTS (SELECT 1 FROM items WHERE folder = ?1 AND hash = ?2)",
                            params![folder, hash.as_bytes()],
                            |row| row.get(0),
                        )
                        .map_err(text)?;
                    if known {
                        continue;
                    }
                    let (name, bytes) = self.save_image(&hash, &image)?;
                    self.db.execute(
                        "INSERT INTO items (folder, hash, file, width, height, bytes, used, position)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                        params![folder, hash.as_bytes(), name, image.width(), image.height(), bytes, position],
                    )
                }
            }
            .map_err(text)?;
        }
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn history(test: &str) -> (History, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("knackpad-history-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (History::open(&dir).unwrap(), dir)
    }

    fn excerpts(items: &[Item]) -> Vec<&str> {
        items.iter().map(|item| item.excerpt.as_str()).collect()
    }

    #[test]
    fn copying_again_moves_to_the_top_and_pins_stay_first() {
        let (history, _) = history("order");
        for content in ["one", "two", "three", "one"] {
            history.add_text(content).unwrap();
        }
        let items = history.list("", "", None).unwrap();
        assert_eq!(excerpts(&items), ["one", "three", "two"]);
        history.pin(items[2].id, true).unwrap();
        assert_eq!(
            excerpts(&history.list("", "", None).unwrap()),
            ["two", "one", "three"]
        );
        assert_eq!(excerpts(&history.list("", "TH", None).unwrap()), ["three"]);

        history.prune(1).unwrap();
        assert_eq!(
            excerpts(&history.list("", "", None).unwrap()),
            ["two", "one"]
        );
        history.clear().unwrap();
        assert_eq!(excerpts(&history.list("", "", None).unwrap()), ["two"]);
    }

    #[test]
    fn images_are_stored_once_with_a_thumbnail_and_removed_with_their_files() {
        let (history, dir) = history("image");
        let image = RgbaImage::from_fn(600, 300, |x, y| Rgba([x as u8, y as u8, 9, 255]));
        history.add_text("%_").unwrap();
        history.add_image(image.clone()).unwrap();
        history.add_image(image.clone()).unwrap();
        let items = history.list("", "", Some(Kind::Image)).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].width, items[0].height), (600, 300));

        let file = history.image_file(items[0].id, false).unwrap();
        assert_eq!(image::open(&file).unwrap().to_rgba8(), image);
        let thumb = history.image_file(items[0].id, true).unwrap();
        assert_eq!(
            image::open(&thumb).unwrap().to_rgba8().dimensions(),
            (240, 120)
        );
        // A query is plain text, not a pattern, and never matches images.
        assert_eq!(excerpts(&history.list("", "%", None).unwrap()), ["%_"]);

        history.remove(items[0].id).unwrap();
        assert!(!file.exists() && !thumb.exists());
        // Everything is still there after a restart.
        drop(history);
        assert_eq!(
            excerpts(&History::open(&dir).unwrap().list("", "", None).unwrap()),
            ["%_"]
        );
    }

    #[test]
    fn an_empty_alpha_channel_means_opaque() {
        let (history, _) = history("alpha");
        history
            .add_image(RgbaImage::from_pixel(4, 4, Rgba([10, 20, 30, 0])))
            .unwrap();
        let id = history.list("", "", None).unwrap()[0].id;
        let stored = image::open(history.image_file(id, false).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(stored.get_pixel(0, 0), &Rgba([10, 20, 30, 255]));
    }

    #[test]
    fn folders_keep_their_items_through_moves_renames_and_clearing() {
        let (history, _) = history("folders");
        assert_eq!(history.add_folder("Work / 命令").unwrap(), "Work/命令");
        history.add_folder("Workshop").unwrap();
        assert_eq!(
            history.folders().unwrap(),
            ["Work", "Work/命令", "Workshop"]
        );
        assert!(history.add_folder("a//b").is_err());

        history.add_text("ls").unwrap();
        history
            .add_image(RgbaImage::from_pixel(8, 8, Rgba([1, 2, 3, 255])))
            .unwrap();
        let items = history.list("", "", None).unwrap();
        let picture = history.image_file(items[0].id, false).unwrap();
        for item in &items {
            history.file_into(item.id, "Work/命令").unwrap();
            history.file_into(item.id, "Work/命令").unwrap();
        }
        history.clear().unwrap();
        history.prune(0).unwrap();
        assert!(history.list("", "", None).unwrap().is_empty());
        // Shown under the folder above too, but not under a similar name.
        assert_eq!(history.list("Work", "", None).unwrap().len(), 2);
        assert!(history.list("Workshop", "", None).unwrap().is_empty());
        assert!(picture.exists());

        assert!(history.rename_folder("Work", "Workshop").is_err());
        assert_eq!(history.rename_folder("Work", "Job").unwrap(), "Job");
        assert_eq!(history.folders().unwrap(), ["Job", "Job/命令", "Workshop"]);
        let items = history.list("Job/命令", "", None).unwrap();
        history.file_into(items[0].id, "Workshop").unwrap();
        assert_eq!(history.list("Job", "", None).unwrap().len(), 1);

        history.remove_folder("Job").unwrap();
        history.remove_folder("Workshop").unwrap();
        assert!(history.folders().unwrap().is_empty() && !picture.exists());
    }

    #[test]
    fn texts_can_be_written_changed_and_brought_back() {
        let (history, _) = history("edit");
        history.add_folder("Work").unwrap();
        let first = history.new_text("Work", "one").unwrap();
        let second = history.new_text("Work", "two").unwrap();
        assert!(history.new_text("Work", "one").is_err());
        assert!(history.new_text("Work", " \n").is_err());
        assert!(history.set_text(first, "two").is_err());
        history.set_text(first, "one").unwrap();
        history.set_text(first, "ONE").unwrap();
        assert_eq!(
            excerpts(&history.list("Work", "", None).unwrap()),
            ["two", "ONE"]
        );

        history.pin(first, true).unwrap();
        history.take_out(first).unwrap();
        history.take_out(second).unwrap();
        history.remove_folder("Work").unwrap();
        assert_eq!(history.restore().unwrap(), Some((second, "Work".into())));
        assert_eq!(history.restore().unwrap(), Some((first, "Work".into())));
        assert_eq!(history.restore().unwrap(), None);
        assert_eq!(history.folders().unwrap(), ["Work"]);
        assert_eq!(
            excerpts(&history.list("Work", "", None).unwrap()),
            ["ONE", "two"]
        );

        // Copied again after it was removed: there is still only one.
        history.add_text("again").unwrap();
        history
            .take_out(history.list("", "", None).unwrap()[0].id)
            .unwrap();
        history.add_text("again").unwrap();
        let copied = history.list("", "", None).unwrap()[0].id;
        assert_eq!(history.restore().unwrap(), Some((copied, String::new())));

        history
            .add_image(RgbaImage::from_pixel(8, 8, Rgba([1, 2, 3, 255])))
            .unwrap();
        let picture = history.list("", "", Some(Kind::Image)).unwrap()[0].id;
        assert!(history.set_text(picture, "text").is_err());
        let files = [true, false].map(|thumb| history.image_file(picture, thumb).unwrap());
        history.take_out(picture).unwrap();
        assert!(files.iter().all(|file| !file.exists()));
        history.restore().unwrap();
        assert!(files.iter().all(|file| file.exists()));
    }

    #[test]
    fn folders_can_be_moved_with_everything_below_them() {
        let (history, _) = history("move-folder");
        for path in ["A/x/deep", "B/x", "C", "AB"] {
            history.add_folder(path).unwrap();
        }
        history.new_text("A/x/deep", "kept").unwrap();
        let children = |parent: &str| -> Vec<String> {
            let of =
                |path: &String| path.rsplit_once('/').map_or("", |(parent, _)| parent) == parent;
            history.folders().unwrap().into_iter().filter(of).collect()
        };
        assert_eq!(history.move_folder("C", "A", Place::Above).unwrap(), "C");
        assert_eq!(children(""), ["C", "A", "B", "AB"]);
        history.move_folder("C", "B", Place::Below).unwrap();
        assert_eq!(children(""), ["A", "B", "C", "AB"]);

        // Refused, and nothing has changed.
        let before = history.folders().unwrap();
        for (path, target, place) in [
            ("A", "A", Place::Below),
            ("A", "A/x", Place::Inside),
            ("A", "A/x/deep", Place::Above),
            ("A/x", "B", Place::Inside),
            ("A/x", "B/x", Place::Above),
            ("A", "gone", Place::Above),
        ] {
            assert!(
                history.move_folder(path, target, place).is_err(),
                "{path} {target}"
            );
        }
        assert_eq!(history.folders().unwrap(), before);

        assert_eq!(
            history.move_folder("A/x", "C", Place::Inside).unwrap(),
            "C/x"
        );
        assert_eq!(history.list("C/x/deep", "", None).unwrap().len(), 1);
        assert_eq!(children("C/x"), ["C/x/deep"]);
        assert_eq!(history.move_folder("C/x", "A", Place::Above).unwrap(), "x");
        assert_eq!(children(""), ["x", "A", "B", "C", "AB"]);
        assert_eq!(history.list("x", "", None).unwrap()[0].folder, "x/deep");
        // New ones still come last.
        history.add_folder("new").unwrap();
        assert_eq!(children("").last().unwrap(), "new");
    }

    #[test]
    fn items_can_be_put_in_any_order_within_their_folder() {
        let (history, dir) = history("move");
        history.add_folder("Work").unwrap();
        let [c, b, a] = ["c", "b", "a"].map(|name| history.new_text("Work", name).unwrap());
        let order = |history: &History| {
            let items = history.list("Work", "", None).unwrap();
            items
                .iter()
                .map(|item| item.excerpt.clone())
                .collect::<String>()
        };
        assert_eq!(order(&history), "abc");
        history.move_next_to(c, a, false).unwrap();
        assert_eq!(order(&history), "cab");
        history.move_next_to(c, b, true).unwrap();
        assert_eq!(order(&history), "abc");
        history.move_next_to(a, b, true).unwrap();
        history.move_next_to(a, a, true).unwrap();
        assert_eq!(order(&history), "bac");
        // Items stored in the same moment can still be put in order.
        history
            .db
            .execute("UPDATE items SET position = 5", [])
            .unwrap();
        history.move_next_to(c, b, false).unwrap();
        history.move_next_to(a, b, true).unwrap();
        assert_eq!(order(&history), "cba");

        history.pin(b, true).unwrap();
        assert!(history.move_next_to(a, b, false).is_err());
        history.add_text("elsewhere").unwrap();
        let elsewhere = history.list("", "", None).unwrap()[0].id;
        assert!(history.move_next_to(a, elsewhere, false).is_err());
        drop(history);
        assert_eq!(order(&History::open(&dir).unwrap()), "bca");
    }

    #[test]
    fn a_store_from_before_ordering_keeps_its_order() {
        let (history, dir) = history("migrate");
        for content in ["one", "two", "three"] {
            history.add_text(content).unwrap();
        }
        history
            .db
            .execute("UPDATE items SET used = position", [])
            .unwrap();
        history
            .db
            .execute("ALTER TABLE items DROP COLUMN position", [])
            .unwrap();
        drop(history);
        let history = History::open(&dir).unwrap();
        assert_eq!(
            excerpts(&history.list("", "", None).unwrap()),
            ["three", "two", "one"]
        );
        history.add_text("one").unwrap();
        assert_eq!(
            excerpts(&history.list("", "", None).unwrap()),
            ["one", "three", "two"]
        );
    }

    #[test]
    fn importing_keeps_the_order_and_can_be_repeated() {
        let (history, _) = history("import");
        history.add_text("mine").unwrap();
        let batch = || {
            vec![
                Imported::Text("first".into()),
                Imported::Text("second".into()),
            ]
        };
        assert_eq!(history.import("", batch()).unwrap(), 2);
        assert_eq!(history.import("", batch()).unwrap(), 0);
        assert_eq!(
            excerpts(&history.list("", "", None).unwrap()),
            ["mine", "first", "second"]
        );
    }
}
