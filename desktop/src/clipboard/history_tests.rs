//! The history on a real disk, with the key DPAPI keeps for whoever runs the
//! tests: what goes in comes out, and cannot be found in between.

use std::path::Path;

use image::{DynamicImage, Rgba, RgbaImage};
use zephium_credentials::dpapi::protect_current_user;
use zephium_store::clipboard::ClipboardSource;

use super::super::picture::{prepare, Picture};
use super::super::source::Skip;
use super::*;

struct Desk {
    dir: tempfile::TempDir,
    store: Arc<SqliteStore>,
    history: History,
}

/// A history in a folder of its own, as `init` makes it.
fn desk() -> Desk {
    open(tempfile::tempdir().unwrap())
}

fn open(dir: tempfile::TempDir) -> Desk {
    let store = Arc::new(SqliteStore::open(dir.path()).unwrap());
    let history = History::new(store.clone(), dir.path().join("clipboard"));
    Desk {
        dir,
        store,
        history,
    }
}

impl Desk {
    /// Closes everything and starts again, `between` seeing the files alone.
    fn restarted(self, between: impl FnOnce(&Path)) -> Self {
        let Self {
            dir,
            store,
            history,
        } = self;
        drop(history);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let _ = store.shutdown_until(deadline);
        drop(store);
        between(dir.path());
        open(dir)
    }

    fn found(&self, text: &str) -> Vec<String> {
        self.list(text).entries.into_iter().map(shown).collect()
    }

    fn list(&self, text: &str) -> Listed {
        let wanted = Wanted {
            text: text.into(),
            limit: 100,
            ..Wanted::default()
        };
        self.history.list(&wanted).unwrap()
    }
}

fn shown(entry: Entry) -> String {
    match entry.text {
        Some(text) => text,
        None if entry.record.is_image => "picture".into(),
        None => "unreadable".into(),
    }
}

fn from(app: &str, host: Option<&str>, title: Option<&str>) -> ClipboardSource {
    ClipboardSource {
        kind: Some("zephium".into()),
        app: Some(app.into()),
        site_host: host.map(Into::into),
        site_title: title.map(Into::into),
        ..ClipboardSource::default()
    }
}

/// Large enough for a thumbnail of its own.
fn drawing(seed: u8) -> Picture {
    let pixels = RgbaImage::from_fn(700, 30, |x, y| {
        Rgba([x as u8 ^ seed, y as u8, (x * y) as u8, 255])
    });
    prepare(DynamicImage::from(pixels)).unwrap()
}

/// Every file below `root` that holds `needle`.
fn holding(root: &Path, needle: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(holding(&path, needle));
        } else if let Ok(bytes) = std::fs::read(&path) {
            if bytes.windows(needle.len()).any(|part| part == needle) {
                found.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    found
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn what_was_copied_comes_back_whole_and_is_nowhere_on_the_disk() {
    let desk = desk();
    let secret = "kata sandi: rahasia-9f2c ✓\r\nbaris kedua";
    let drawn = drawing(1);
    desk.history
        .keep_text(secret, from("Zephium", Some("a.test"), None), 1_000)
        .unwrap();
    desk.history
        .keep_picture(&drawn, ClipboardSource::default(), 2_000)
        .unwrap();

    let desk = desk.restarted(|root| {
        for needle in [
            "rahasia-9f2c".as_bytes(),
            "baris kedua".as_bytes(),
            // The names entries had: anyone can compute these and compare.
            hex(&keep::digest(secret)).as_bytes(),
            hex(&drawn.digest).as_bytes(),
            PNG,
            b"IHDR",
        ] {
            assert_eq!(holding(root, needle), Vec::<String>::new());
        }
        // The search is worth something: what is not secret is found.
        assert_eq!(holding(root, b"a.test"), ["meta.sqlite"]);
        let names: Vec<_> = std::fs::read_dir(root.join("clipboard"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 2);
        assert!(names.iter().all(|name| name.ends_with(".sealed")));
    });

    // A new start opens it with the key it kept.
    let listed = desk.list("");
    assert_eq!(
        (listed.matching, listed.total, listed.locked),
        (2, 2, false)
    );
    let [picture, text] = &listed.entries[..] else {
        panic!("two entries");
    };
    assert_eq!(text.text.as_deref(), Some(secret));
    assert_eq!((text.record.chars, text.record.lines), (Some(39), Some(2)));
    let whole = desk.history.get(&text.record.id).unwrap();
    assert_eq!(whole.text.as_deref(), Some(secret));
    assert!(whole.record.text.is_none() && whole.record.preview.is_some());
    let file = |name: &Option<String>| desk.history.picture(name.as_deref().unwrap());
    assert_eq!(file(&picture.record.image_file), Some(drawn.png));
    assert_eq!(file(&picture.record.thumb_file), Some(drawn.thumbnail));
}

#[test]
fn a_sealed_file_opens_only_under_its_own_name() {
    let desk = desk();
    for (seed, at) in [(1, 1), (2, 2)] {
        desk.history
            .keep_picture(&drawing(seed), ClipboardSource::default(), at)
            .unwrap();
    }
    let files: Vec<String> = desk
        .list("")
        .entries
        .into_iter()
        .filter_map(|entry| entry.record.image_file)
        .collect();
    let folder = desk.dir.path().join("clipboard");
    let [first, second] = &files[..] else {
        panic!("two pictures");
    };
    std::fs::copy(folder.join(first), folder.join(second)).unwrap();
    assert!(desk.history.picture(first).is_some());
    assert_eq!(desk.history.picture(second), None, "another's content");
    let mut bytes = std::fs::read(folder.join(first)).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(folder.join(first), bytes).unwrap();
    assert_eq!(desk.history.picture(first), None, "changed");
    // Nothing but a sealed picture is ever handed out.
    let plain = "0".repeat(64) + ".sealed";
    std::fs::write(folder.join(&plain), drawing(1).png).unwrap();
    assert_eq!(desk.history.picture(&plain), None);
    let page = "0".repeat(64) + ".png";
    std::fs::write(folder.join(&page), b"<html>").unwrap();
    assert_eq!(desk.history.picture(&page), None);
}

#[test]
fn the_same_content_is_one_entry_before_and_after_a_restart() {
    let desk = desk();
    let keep = |desk: &Desk, text: &str, at| {
        desk.history
            .keep_text(text, ClipboardSource::default(), at)
            .unwrap();
    };
    keep(&desk, "a\r\nb", 1);
    keep(&desk, "a\nb", 2);
    let desk = desk.restarted(|_| {});
    keep(&desk, "a\nb", 3);
    keep(&desk, "a b", 4);
    desk.history
        .keep_picture(&drawing(1), ClipboardSource::default(), 5)
        .unwrap();
    desk.history
        .keep_picture(&drawing(1), ClipboardSource::default(), 6)
        .unwrap();
    assert_eq!(desk.found(""), ["picture", "a b", "a\r\nb"]);
}

#[test]
fn a_search_reads_whole_texts_and_sources_and_takes_every_sign_literally() {
    let desk = desk();
    let long = format!("{} JARUM di akhir", "jerami ".repeat(20_000));
    for (at, (text, source)) in [
        (
            "let total = 100%;",
            from("Zephium", Some("github.com"), Some("Pull request")),
        ),
        ("Catatan RAPAT Ünï", from("Notepad", None, None)),
        (long.as_str(), from("Tool", None, None)),
    ]
    .into_iter()
    .enumerate()
    {
        desk.history.keep_text(text, source, at as i64).unwrap();
    }
    desk.history
        .keep_picture(&drawing(1), from("Snipping Tool", None, None), 9)
        .unwrap();
    let count = |text: &str| desk.found(text).len();
    assert_eq!(desk.found("rapat ünï"), ["Catatan RAPAT Ünï"]);
    assert_eq!(count("jarum di akhir"), 1, "past the preview");
    assert_eq!(desk.found("github"), ["let total = 100%;"]);
    assert_eq!(desk.found("pull req"), ["let total = 100%;"]);
    assert_eq!(desk.found("notepad"), ["Catatan RAPAT Ünï"]);
    assert_eq!(desk.found("snipping"), ["picture"]);
    assert_eq!(desk.found("0%"), ["let total = 100%;"]);
    assert_eq!((count("%"), count("_"), count("' OR 1=1 --")), (1, 0, 0));
    assert_eq!((count("  "), count("tool")), (4, 2));
    assert_eq!(count(&"x".repeat(MAX_QUERY_BYTES + 1)), 0);

    // Filters and pages apply to what was found.
    let page = |kind, offset, limit| {
        let wanted = Wanted {
            kind,
            text: "t".into(),
            offset,
            limit,
            ..Wanted::default()
        };
        let listed = desk.history.list(&wanted).unwrap();
        let ids: Vec<_> = listed.entries.into_iter().map(|e| e.record.id).collect();
        (ids, listed.matching, listed.total)
    };
    let (all, matching, total) = page(ClipboardKindFilter::All, 0, 100);
    assert_eq!((all.len(), matching, total), (4, 4, 4));
    let paged: Vec<_> = (0..5)
        .flat_map(|at| page(ClipboardKindFilter::All, at, 1).0)
        .collect();
    assert_eq!(paged, all);
    assert_eq!(page(ClipboardKindFilter::Image, 0, 100).1, 1);
}

/// Puts entries back as META v35 kept them: plain, under plain names.
fn unseal_on_disk(root: &Path, entries: &[(&str, bool)], pictures: &[&Picture]) {
    let folder = root.join("clipboard");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let meta = rusqlite::Connection::open(root.join("meta.sqlite")).unwrap();
    meta.execute_batch("DELETE FROM clipboard_history; DELETE FROM clipboard_key;")
        .unwrap();
    for (at, (text, pinned)) in entries.iter().enumerate() {
        meta.execute(
            "INSERT INTO clipboard_history (id, kind, sealed, text_content, text_preview,
                 char_count, line_count, byte_size, content_hash, source_kind, source_app,
                 pinned, created_at, last_used_at)
             VALUES (?1, 'text', 0, CAST(?2 AS BLOB), CAST(?2 AS BLOB), ?3, 1, ?4, ?5,
                 'windows', 'Notepad', ?6, ?7, ?7)",
            rusqlite::params![
                zephium_core::ids::ItemId::generate().to_string(),
                text,
                text.chars().count() as i64,
                text.len() as i64,
                hex(&keep::digest(text)),
                pinned,
                at as i64 + 1,
            ],
        )
        .unwrap();
    }
    for picture in pictures {
        let name = hex(&picture.digest);
        for (file, bytes) in [
            (format!("{name}.png"), &picture.png),
            (format!("{name}.thumb.png"), &picture.thumbnail),
        ] {
            std::fs::write(folder.join(file), bytes).unwrap();
        }
        meta.execute(
            "INSERT INTO clipboard_history (id, kind, sealed, image_path, thumb_path, width,
                 height, byte_size, content_hash, pinned, created_at, last_used_at)
             VALUES (?1, 'image', 0, ?2 || '.png', ?2 || '.thumb.png', ?3, ?4, ?5, ?2, 1, 50, 60)",
            rusqlite::params![
                zephium_core::ids::ItemId::generate().to_string(),
                name,
                picture.width,
                picture.height,
                picture.png.len() as i64,
            ],
        )
        .unwrap();
    }
}

#[test]
fn entries_from_before_are_sealed_without_losing_one() {
    let drawn = drawing(3);
    let plain = [("rahasia-lama 1", true), ("rahasia-lama 2", false)];
    let desk = desk().restarted(|root| {
        unseal_on_disk(root, &plain, &[&drawn]);
        assert!(!holding(root, b"rahasia-lama").is_empty());
        assert_eq!(holding(root, PNG).len(), 2);
    });
    // Until then they are listed, searched and shown as they are.
    let before = desk.list("");
    assert_eq!(before.total, 3);
    assert_eq!(desk.found("lama 2"), ["rahasia-lama 2"]);
    let meta: Vec<_> = before
        .entries
        .iter()
        .map(|entry| {
            let at = (entry.record.created_at, entry.record.last_used_at);
            (entry.record.id.clone(), entry.record.pinned, at)
        })
        .collect();
    let picture = |desk: &Desk| {
        let entry = desk.list("").entries.remove(0);
        let file = |name: Option<String>| desk.history.picture(&name.unwrap());
        (file(entry.record.image_file), file(entry.record.thumb_file))
    };
    let whole = (Some(drawn.png.clone()), Some(drawn.thumbnail.clone()));
    assert_eq!(picture(&desk), whole);

    desk.history.tidy();
    let after = desk.list("");
    assert!(after.entries.iter().all(|entry| entry.record.sealed));
    let kept: Vec<_> = after
        .entries
        .iter()
        .map(|entry| {
            let at = (entry.record.created_at, entry.record.last_used_at);
            (entry.record.id.clone(), entry.record.pinned, at)
        })
        .collect();
    assert_eq!(kept, meta);
    assert_eq!(
        desk.found(""),
        ["picture", "rahasia-lama 2", "rahasia-lama 1"]
    );
    assert_eq!(picture(&desk), whole);
    // Copied again, it is still the same entry.
    desk.history
        .keep_text("rahasia-lama 1", ClipboardSource::default(), 99)
        .unwrap();
    desk.history
        .keep_picture(&drawn, ClipboardSource::default(), 98)
        .unwrap();
    assert_eq!(desk.list("").total, 3);

    // Already with the store open, so before anything closes the log.
    for needle in [&b"rahasia-lama"[..], PNG, hex(&drawn.digest).as_bytes()] {
        assert_eq!(holding(desk.dir.path(), needle), Vec::<String>::new());
    }
    let desk = desk.restarted(|root| {
        assert_eq!(holding(root, b"rahasia-lama"), Vec::<String>::new());
    });
    desk.history.tidy();
    assert_eq!(desk.list("").total, 3);
}

#[test]
fn a_log_that_could_not_be_emptied_is_at_the_next_start() {
    let desk = desk().restarted(|root| {
        unseal_on_disk(root, &[("rahasia-log", false)], &[]);
    });
    // Another reader holds on to the log while the entry is sealed.
    let reader = rusqlite::Connection::open(desk.dir.path().join("meta.sqlite")).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let rows = |sql: &str| reader.query_row(sql, [], |row| row.get::<_, i64>(0));
    assert_eq!(rows("SELECT count(*) FROM clipboard_history").unwrap(), 1);
    desk.history.tidy();
    assert!(desk.list("").entries[0].record.sealed);
    assert!(!holding(desk.dir.path(), b"rahasia-log").is_empty());
    reader.execute_batch("COMMIT").unwrap();
    drop(reader);
    desk.history.tidy();
    assert_eq!(
        holding(desk.dir.path(), b"rahasia-log"),
        Vec::<String>::new()
    );
}

#[test]
fn sealing_cut_short_goes_on_at_the_next_start() {
    let (drawn, lost) = (drawing(4), drawing(5));
    let desk = desk().restarted(|root| {
        unseal_on_disk(root, &[("teks", false)], &[&drawn, &lost]);
        // One picture is gone, and another write was left half done.
        let name = hex(&lost.digest);
        std::fs::remove_file(root.join(format!("clipboard/{name}.png"))).unwrap();
        std::fs::write(root.join(format!("clipboard/.{name}.sealed.tmp")), b"x").unwrap();
    });
    // The key was made and a sealed copy written, and then the power went.
    let key = desk.history.key_to_seal().unwrap();
    let hash = name_of(&key, &drawn.digest);
    let written = desk
        .history
        .write_picture(&key, &hash, &drawn.png, &drawn.thumbnail);
    assert!(written.is_some());
    let desk = desk.restarted(|_| {});
    desk.history.tidy();
    assert_eq!(desk.found(""), ["picture", "teks"]);
    let entry = desk.list("").entries.remove(0);
    assert_eq!(entry.record.hash, hash);
    let file = entry.record.image_file.unwrap();
    assert_eq!(desk.history.picture(&file), Some(drawn.png));
    let left = std::fs::read_dir(desk.dir.path().join("clipboard")).unwrap();
    assert_eq!(left.count(), 2, "nothing plain and nothing half written");
}

#[test]
fn a_key_of_another_account_locks_the_history_and_loses_nothing() {
    let desk = desk();
    desk.history
        .keep_text("teks", ClipboardSource::default(), 1)
        .unwrap();
    let set = |root: &Path, kept: &[u8]| {
        rusqlite::Connection::open(root.join("meta.sqlite"))
            .unwrap()
            .execute("UPDATE clipboard_key SET kept = ?1", [kept])
            .unwrap();
    };
    let mut own = Vec::new();
    let desk = desk.restarted(|root| {
        own = rusqlite::Connection::open(root.join("meta.sqlite"))
            .unwrap()
            .query_row("SELECT kept FROM clipboard_key", [], |row| row.get(0))
            .unwrap();
        // Sealed by the same system, and not for this.
        let other = protect_current_user(&[7; 64], b"something else").unwrap();
        set(root, other.as_bytes());
    });
    let listed = desk.list("");
    assert!(listed.locked && listed.entries.is_empty());
    assert_eq!(listed.total, 1);
    assert!(desk.list("teks").locked);
    let refused = desk
        .history
        .keep_text("baru", ClipboardSource::default(), 2);
    assert_eq!(refused, Err(Skip::Locked));
    desk.history.tidy();
    assert_eq!(desk.list("").total, 1);

    // Back where it belongs, everything is.
    let desk = desk.restarted(|root| set(root, &own));
    assert_eq!(desk.found(""), ["teks"]);

    // Cleared, it starts over with a key of its own.
    let desk = desk.restarted(|root| set(root, b"broken"));
    assert!(desk.list("").locked);
    assert!(desk.history.forget_all());
    assert!(!desk.list("").locked);
    desk.history
        .keep_text("baru", ClipboardSource::default(), 3)
        .unwrap();
    assert_eq!(desk.found(""), ["baru"]);
}

#[test]
fn forgetting_everything_takes_the_key_along() {
    let desk = desk();
    let kept = |desk: &Desk| match desk.history.call(ClipboardStoreCall::Key) {
        ClipboardStoreReply::Key(kept) => kept,
        _ => panic!("no answer"),
    };
    assert_eq!(kept(&desk), None, "none is made before it is needed");
    let drawn = drawing(6);
    desk.history
        .keep_picture(&drawn, ClipboardSource::default(), 1)
        .unwrap();
    let first = kept(&desk).unwrap();
    let file = desk.list("").entries.remove(0).record.image_file.unwrap();
    let path = desk.dir.path().join("clipboard").join(&file);
    let saved = std::fs::read(&path).unwrap();
    assert!(desk.history.forget_all());
    assert!(!path.exists());
    assert_eq!(kept(&desk), None);
    // A file someone kept aside does not open any more.
    desk.history
        .keep_picture(&drawn, ClipboardSource::default(), 2)
        .unwrap();
    assert_ne!(kept(&desk).unwrap(), first);
    std::fs::write(&path, saved).unwrap();
    assert_eq!(desk.history.picture(&file), None);
}
