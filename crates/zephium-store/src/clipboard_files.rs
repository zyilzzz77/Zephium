//! The pictures of the clipboard history, as files beside the database. Their
//! bytes are sealed by the caller; only files from before sealing are plain
//! PNG, and are called so.
//!
//! A file is written whole under a temporary name and then renamed, before the
//! row that names it exists. A crash between the two leaves a file no row
//! names, which the next start removes.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::hub::media::publish_file;

#[derive(Clone, Debug)]
pub struct ClipboardFiles {
    root: PathBuf,
}

/// `<64 hexadecimal digits>.sealed`, `.thumb.sealed`, or the same as `.png`
/// from before sealing, and nothing else.
fn is_picture(name: &str) -> bool {
    let hash = name
        .strip_suffix(".sealed")
        .or_else(|| name.strip_suffix(".png"))
        .map(|stem| stem.strip_suffix(".thumb").unwrap_or(stem));
    hash.is_some_and(|hash| {
        hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn temporary(name: &str) -> String {
    format!(".{name}.tmp")
}

fn is_temporary(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|name| name.strip_suffix(".tmp"))
        .is_some_and(is_picture)
}

impl ClipboardFiles {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn path(&self, name: &str) -> std::io::Result<PathBuf> {
        if is_picture(name) {
            Ok(self.root.join(name))
        } else {
            Err(std::io::ErrorKind::InvalidInput.into())
        }
    }

    /// Writes a picture whole or not at all. The name is its content, so one
    /// already there is the same picture.
    pub fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        let path = self.path(name)?;
        if path.is_file() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.root)?;
        let staged = self.root.join(temporary(name));
        let written = (|| {
            let mut file = std::fs::File::create(&staged)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            publish_file(&staged, &path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&staged);
        }
        written
    }

    /// Reads a picture no larger than `max` bytes.
    pub fn read(&self, name: &str, max: usize) -> Option<Vec<u8>> {
        is_picture(name)
            .then(|| crate::read_contained(&self.root, &[name], max))
            .flatten()
    }

    pub fn remove(&self, names: &[String]) {
        for name in names {
            if let Ok(path) = self.path(name) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Removes pictures nothing names any more. They are written over first,
    /// so the freed part of the disk no longer shows a plain one.
    pub fn shred(&self, names: &[String]) {
        for name in names {
            let Ok(path) = self.path(name) else {
                continue;
            };
            // Only what would be read as this very picture is written to.
            if let Some(shown) = self.read(name, usize::MAX) {
                let _ = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .and_then(|mut file| {
                        file.write_all(&vec![0; shown.len()])?;
                        file.sync_all()
                    });
            }
            let _ = std::fs::remove_file(path);
        }
    }

    /// Removes the pictures and unfinished writes no entry names, and returns
    /// the named ones that are missing. Anything else in the folder is left.
    pub fn sweep(&self, named: &[String]) -> std::io::Result<Vec<String>> {
        let named: HashSet<&str> = named.iter().map(String::as_str).collect();
        let mut present = HashSet::new();
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(named.into_iter().map(Into::into).collect())
            }
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !entry.file_type()?.is_file() {
                continue;
            }
            if named.contains(name.as_str()) {
                present.insert(name);
            } else if is_picture(&name) {
                // One from before sealing is a picture anyone can open.
                self.shred(&[name]);
            } else if is_temporary(&name) {
                remove_orphan(&entry.path());
            }
        }
        Ok(named
            .into_iter()
            .filter(|name| !present.contains(*name))
            .map(Into::into)
            .collect())
    }
}

fn remove_orphan(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(seed: u8, suffix: &str) -> String {
        format!("{seed:064x}{suffix}")
    }

    #[test]
    fn a_picture_is_written_once_and_read_back_within_its_bound() {
        let dir = tempfile::tempdir().unwrap();
        let files = ClipboardFiles::new(dir.path().join("clipboard"));
        let name = named(1, ".sealed");
        files.write(&name, b"picture").unwrap();
        files.write(&name, b"ignored").unwrap();
        assert_eq!(files.read(&name, 7).as_deref(), Some(&b"picture"[..]));
        assert_eq!(files.read(&name, 6), None);
        files.remove(std::slice::from_ref(&name));
        assert_eq!(files.read(&name, 7), None);
    }

    #[test]
    fn only_picture_names_reach_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let files = ClipboardFiles::new(dir.path().to_owned());
        for name in [
            "../a.png",
            "a.png",
            "C:\\x.png",
            "",
            &named(1, ".svg"),
            &named(1, ".sealed.png.thumb"),
            &named(1, ".sealed:x"),
        ] {
            assert!(files.write(name, b"x").is_err());
            assert_eq!(files.read(name, 10), None);
        }
    }

    #[test]
    fn a_plain_picture_is_written_over_before_it_goes() {
        let dir = tempfile::tempdir().unwrap();
        let files = ClipboardFiles::new(dir.path().to_owned());
        let (plain, other) = (named(1, ".png"), named(2, ".thumb.png"));
        files.write(&plain, b"picture").unwrap();
        // Still open elsewhere, it can be seen after its name is gone.
        let mut seen = std::fs::File::open(dir.path().join(&plain)).unwrap();
        files.shred(&[plain.clone(), other, "notes.txt".into()]);
        assert_eq!(files.read(&plain, 100), None);
        let mut left = Vec::new();
        std::io::Read::read_to_end(&mut seen, &mut left).unwrap();
        assert_eq!(left, [0; 7]);
    }

    #[test]
    fn a_start_removes_orphans_and_reports_what_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let files = ClipboardFiles::new(dir.path().to_owned());
        // Either form may be kept or left over: a start can end half way
        // through sealing what was there before.
        let (kept, orphan, thumb) = (
            named(1, ".png"),
            named(2, ".sealed"),
            named(3, ".thumb.png"),
        );
        for name in [&kept, &orphan, &thumb] {
            files.write(name, b"x").unwrap();
        }
        let mut left_over = std::fs::File::open(dir.path().join(&thumb)).unwrap();
        let unfinished = dir.path().join(temporary(&named(4, ".png")));
        std::fs::write(&unfinished, b"x").unwrap();
        let other = dir.path().join("notes.txt");
        std::fs::write(&other, b"x").unwrap();

        let missing = named(5, ".png");
        assert_eq!(
            files.sweep(&[kept.clone(), missing.clone()]).unwrap(),
            [missing]
        );
        assert!(files.read(&kept, 1).is_some());
        assert!(files.read(&orphan, 1).is_none() && files.read(&thumb, 1).is_none());
        assert!(!unfinished.exists() && other.exists());
        let mut seen = Vec::new();
        std::io::Read::read_to_end(&mut left_over, &mut seen).unwrap();
        assert_eq!(seen, [0], "written over");

        let absent = ClipboardFiles::new(dir.path().join("none"));
        assert_eq!(absent.sweep(std::slice::from_ref(&kept)).unwrap(), [kept]);
    }
}
