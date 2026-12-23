//! Files the interface names, read from the folder they belong in and from
//! nowhere else.
//!
//! A name is one ordinary component, so nothing in it climbs out of the
//! folder, names another volume or opens a second stream of a file. Nor is
//! what lies in the folder taken on trust: a link or a junction standing in
//! for a file, or for a folder on the way to it, is refused, and what is read
//! is the very file that was checked.

use std::fs::File;
use std::io::Read as _;
use std::path::Path;

/// Whether `part` is a name Zephium gives its own files: ASCII letters,
/// digits, `-`, `_` and single dots, and no device Windows knows by name.
fn plain(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default();
    let numbered = |prefix: &str| {
        stem.len() == 4
            && stem
                .get(..3)
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
            && stem.as_bytes()[3].is_ascii_digit()
    };
    let device = ["con", "prn", "aux", "nul"]
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
        || numbered("com")
        || numbered("lpt");
    part.len() <= 128
        && !stem.is_empty()
        && !device
        && !part.contains("..")
        && !part.ends_with('.')
        && part
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Reads the file `parts` name below `root`, when it is a regular one of at
/// most `max` bytes. `root` must be a folder itself; where those above it
/// lead is the person's own affair, who may keep their data on another drive.
pub fn read_contained(root: &Path, parts: &[&str], max: usize) -> Option<Vec<u8>> {
    if parts.is_empty() || !parts.iter().all(|part| plain(part)) {
        return None;
    }
    if !std::fs::symlink_metadata(root).ok()?.is_dir() {
        return None;
    }
    let mut path = std::fs::canonicalize(root).ok()?;
    path.extend(parts);
    let file = open_itself(&path)?;
    let size = file
        .metadata()
        .ok()
        .filter(std::fs::Metadata::is_file)?
        .len();
    if size > max as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).ok()?);
    file.take((max as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= max).then_some(bytes)
}

/// Opens what lies at `path` itself, never what a link there or on the way
/// leads to, nor a second name of a file kept elsewhere.
#[cfg(target_os = "windows")]
fn open_itself(path: &Path) -> Option<File> {
    use std::os::windows::ffi::OsStringExt as _;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED,
    };

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .ok()?;
    let handle = HANDLE(file.as_raw_handle());
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the open file outlives the call, and the output is initialized.
    unsafe { GetFileInformationByHandle(handle, &mut information) }.ok()?;
    let mut name = vec![0; 32768];
    // SAFETY: as above; the length written is checked against the buffer.
    let length =
        unsafe { GetFinalPathNameByHandleW(handle, &mut name, FILE_NAME_NORMALIZED) } as usize;
    let there = name.get(..length).filter(|name| !name.is_empty())?;
    (information.nNumberOfLinks == 1 && std::ffi::OsString::from_wide(there) == path.as_os_str())
        .then_some(file)
}

#[cfg(not(target_os = "windows"))]
fn open_itself(path: &Path) -> Option<File> {
    use std::os::unix::fs::MetadataExt as _;

    let file = File::open(path).ok()?;
    let (opened, named) = (file.metadata().ok()?, std::fs::symlink_metadata(path).ok()?);
    (opened.nlink() == 1
        && (opened.dev(), opened.ino()) == (named.dev(), named.ino())
        && std::fs::canonicalize(path).is_ok_and(|there| there == path))
    .then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `folder/profile/picture` with bytes in it, and a secret beside `folder`.
    fn laid_out() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("folder");
        std::fs::create_dir_all(root.join("profile")).unwrap();
        std::fs::write(root.join("profile/picture"), b"picture").unwrap();
        std::fs::create_dir(dir.path().join("elsewhere")).unwrap();
        std::fs::write(dir.path().join("elsewhere/secret.png"), b"secret").unwrap();
        (dir, root)
    }

    /// A folder that leads to another, which needs no special rights.
    fn link_folder(link: &Path, target: &Path) {
        #[cfg(target_os = "windows")]
        assert!(std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .args([link, target])
            .output()
            .is_ok_and(|made| made.status.success()));
        #[cfg(not(target_os = "windows"))]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[test]
    fn a_file_is_read_whole_and_within_its_bound() {
        let (_dir, root) = laid_out();
        let read = |max| read_contained(&root, &["profile", "picture"], max);
        assert_eq!(read(7).as_deref(), Some(&b"picture"[..]));
        assert_eq!(read(6), None);
        assert_eq!(read_contained(&root, &["profile"], 100), None, "a folder");
        assert_eq!(read_contained(&root, &["profile", "none"], 100), None);
        assert_eq!(read_contained(&root, &[], 100), None);
        assert_eq!(read_contained(&root.join("none"), &["a"], 100), None);
    }

    #[test]
    fn no_name_leads_out_of_the_folder() {
        let (dir, root) = laid_out();
        let whole = dir.path().join("elsewhere").join("secret.png");
        for name in [
            "",
            ".",
            "..",
            "...",
            "../elsewhere/secret.png",
            "..\\elsewhere\\secret.png",
            "profile/picture",
            "profile\\picture",
            whole.to_str().unwrap(),
            "C:",
            "C:secret.png",
            "\\\\server\\share\\a.png",
            "\\\\?\\C:\\a.png",
            "%2e%2e",
            "a%00.png",
            "a\0.png",
            "a\n.png",
            "picture.",
            "picture ",
            "PICTUR~1",
            "NUL",
            "aux.png",
            "Com1.png",
            "lpt9",
            "картинка.png",
        ] {
            assert!(!plain(name), "{name:?}");
            assert_eq!(read_contained(&root, &[name], 100), None, "{name:?}");
            assert_eq!(read_contained(&root, &["profile", name], 100), None);
            assert_eq!(read_contained(&root, &[name, "picture"], 100), None);
        }
        for name in ["picture", "a-b_c.thumb.png", "01J8Z", "com", "console.png"] {
            assert!(plain(name), "{name}");
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_second_stream_of_a_file_is_not_served() {
        let (_dir, root) = laid_out();
        let hidden = root.join("profile").join("picture:hidden");
        std::fs::write(&hidden, b"hidden").unwrap();
        assert_eq!(std::fs::read(&hidden).unwrap(), b"hidden");
        for name in ["picture:hidden", "picture::$DATA"] {
            assert_eq!(read_contained(&root, &["profile", name], 100), None);
        }
    }

    #[test]
    fn links_and_junctions_below_the_root_lead_nowhere() {
        let (dir, root) = laid_out();
        let elsewhere = dir.path().join("elsewhere");
        link_folder(&root.join("other"), &elsewhere);
        assert!(root.join("other/secret.png").is_file(), "the link works");
        assert_eq!(read_contained(&root, &["other", "secret.png"], 100), None);

        // The folder itself swapped for a link.
        let swapped = dir.path().join("swapped");
        link_folder(&swapped, &elsewhere);
        assert_eq!(read_contained(&swapped, &["secret.png"], 100), None);

        // A second name of a file from elsewhere.
        std::fs::hard_link(elsewhere.join("secret.png"), root.join("same.png")).unwrap();
        assert_eq!(read_contained(&root, &["same.png"], 100), None);

        // A link to a file, where making one is allowed.
        let link = root.join("link.png");
        #[cfg(target_os = "windows")]
        let made = std::os::windows::fs::symlink_file(elsewhere.join("secret.png"), &link);
        #[cfg(not(target_os = "windows"))]
        let made = std::os::unix::fs::symlink(elsewhere.join("secret.png"), &link);
        if made.is_ok() {
            assert_eq!(read_contained(&root, &["link.png"], 100), None);
        }
    }

    #[test]
    fn the_whole_profile_may_live_on_another_drive() {
        let (dir, _) = laid_out();
        let moved = dir.path().join("moved");
        link_folder(&moved, &dir.path().join("folder"));
        let read = read_contained(&moved.join("profile"), &["picture"], 100);
        assert_eq!(read.as_deref(), Some(&b"picture"[..]));
    }
}
