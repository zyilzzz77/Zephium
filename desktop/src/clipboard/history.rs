//! What was copied, kept so that only this Windows account can read it.
//!
//! Texts, their previews and pictures are sealed before they reach the disk,
//! with a key DPAPI keeps for the current user, and opened again in memory
//! when the interface asks. The store sorts and counts entries without being
//! able to read them, so searching happens here, one entry at a time.
//!
//! A key that does not open (the profile was moved to another account) locks
//! the history: nothing is shown, recorded or thrown away until the person
//! clears it, which also makes a new key.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use zephium_credentials::content_key::{ContentKey, SEAL_OVERHEAD};
use zephium_credentials::dpapi::{EncryptedSecret, Zeroizing};
use zephium_store::clipboard::{
    image_file, thumb_file, ClipboardKindFilter, ClipboardQuery, ClipboardRecord, ClipboardScan,
    ClipboardSealed, ClipboardSourceFilter, MAX_CLIPBOARD_IMAGE_BYTES, MAX_CLIPBOARD_PAGE,
};
use zephium_store::{ClipboardFiles, ClipboardStoreCall, ClipboardStoreReply, SqliteStore};

use super::note;

/// Tells this key from every other secret DPAPI keeps for Zephium.
const PURPOSE: &[u8] = b"clipboard-history";
/// Starts a sealed picture file, and says how it was sealed.
const SEALED_FILE: &[u8] = b"zephium-clip-1\n";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const MAX_QUERY_BYTES: usize = 512;

enum Key {
    Open(Arc<ContentKey>),
    /// Nothing was ever sealed.
    Missing,
    /// There is one, and it does not open here.
    Locked,
    /// The store did not say.
    Unknown,
}

/// What a list asks for.
#[derive(Clone, Debug, Default)]
pub(super) struct Wanted {
    pub kind: ClipboardKindFilter,
    pub source: ClipboardSourceFilter,
    pub text: String,
    pub offset: usize,
    pub limit: usize,
}

/// An entry with its text opened: the preview in a list, all of it alone.
/// None for a picture, and for a text that can no longer be read.
pub(super) struct Entry {
    pub record: ClipboardRecord,
    pub text: Option<String>,
}

#[derive(Default)]
pub(super) struct Listed {
    pub entries: Vec<Entry>,
    pub matching: usize,
    pub total: usize,
    /// The entries are there, and cannot be opened by this account.
    pub locked: bool,
}

pub(super) struct History {
    store: Arc<SqliteStore>,
    files: ClipboardFiles,
    /// Once opened it stays: every reader needs it.
    key: Mutex<Option<Arc<ContentKey>>>,
    /// Held while files, rows and the key they are sealed with change
    /// together, so an entry being added cannot lose the picture, or the key,
    /// another call is letting go of.
    changing: Mutex<()>,
}

/// What a sealed content is bound to: its part in the entry of that name.
fn place(part: &str, name: &str) -> Vec<u8> {
    format!("{part}:{name}").into_bytes()
}

impl History {
    pub(super) fn new(store: Arc<SqliteStore>, root: PathBuf) -> Self {
        Self {
            store,
            files: ClipboardFiles::new(root),
            key: Mutex::new(None),
            changing: Mutex::new(()),
        }
    }

    pub(super) fn call(&self, call: ClipboardStoreCall) -> ClipboardStoreReply {
        self.store.clipboard_call(call)
    }

    fn changing(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn held_key(&self) -> MutexGuard<'_, Option<Arc<ContentKey>>> {
        self.key.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn key(&self) -> Key {
        let mut held = self.held_key();
        if let Some(key) = held.as_ref() {
            return Key::Open(key.clone());
        }
        match self.call(ClipboardStoreCall::Key) {
            ClipboardStoreReply::Key(None) => Key::Missing,
            ClipboardStoreReply::Key(Some(kept)) => {
                let opened = EncryptedSecret::from_bytes(kept)
                    .and_then(|kept| ContentKey::open(&kept, PURPOSE));
                let Ok(key) = opened else {
                    return Key::Locked;
                };
                let key = Arc::new(key);
                *held = Some(key.clone());
                Key::Open(key)
            }
            _ => Key::Unknown,
        }
    }

    /// The key to seal with, made when there is none. Call it while
    /// `changing` is held.
    fn key_to_seal(&self) -> Option<Arc<ContentKey>> {
        match self.key() {
            Key::Open(key) => Some(key),
            Key::Locked | Key::Unknown => None,
            Key::Missing => {
                let (key, kept) = ContentKey::generate(PURPOSE).ok()?;
                let kept = self.call(ClipboardStoreCall::KeepKey(kept.into_bytes()));
                matches!(kept, ClipboardStoreReply::Bool(true)).then(|| {
                    let key = Arc::new(key);
                    *self.held_key() = Some(key.clone());
                    key
                })
            }
        }
    }

    /// `stored` as the bytes that were copied: opened, or as it is when it is
    /// from before sealing.
    fn opened(
        key: Option<&ContentKey>,
        record: &ClipboardRecord,
        part: &str,
        stored: Vec<u8>,
    ) -> Option<Zeroizing<Vec<u8>>> {
        if record.sealed {
            key?.unseal(&place(part, &record.hash), &stored)
        } else {
            Some(Zeroizing::new(stored))
        }
    }

    fn shown(key: Option<&ContentKey>, mut record: ClipboardRecord) -> Entry {
        let text = record
            .preview
            .take()
            .and_then(|stored| Self::opened(key, &record, "preview", stored))
            .and_then(|text| Some(std::str::from_utf8(&text).ok()?.to_owned()));
        record.text = None;
        Entry { record, text }
    }

    /// The entries that match, the last used first.
    pub(super) fn list(&self, wanted: &Wanted) -> Option<Listed> {
        let query = ClipboardQuery {
            kind: wanted.kind,
            source: wanted.source,
            offset: wanted.offset,
            limit: wanted.limit,
        };
        let ClipboardStoreReply::Page(page) = self.call(ClipboardStoreCall::List(query)) else {
            return None;
        };
        let total = page.total;
        let key = match self.key() {
            Key::Open(key) => Some(key),
            Key::Missing => None,
            Key::Unknown => return None,
            Key::Locked => {
                return Some(Listed {
                    total,
                    locked: total > 0,
                    ..Listed::default()
                })
            }
        };
        let words = wanted.text.trim();
        if words.len() > MAX_QUERY_BYTES {
            return Some(Listed {
                total,
                ..Listed::default()
            });
        }
        if !words.is_empty() {
            return self.search(key.as_deref(), wanted, words, total);
        }
        Some(Listed {
            entries: page
                .items
                .into_iter()
                .map(|record| Self::shown(key.as_deref(), record))
                .collect(),
            matching: page.matching,
            total,
            locked: false,
        })
    }

    /// Reads through the entries for `words`, in any case, taken literally.
    /// A text is held only while it is looked at.
    fn search(
        &self,
        key: Option<&ContentKey>,
        wanted: &Wanted,
        words: &str,
        total: usize,
    ) -> Option<Listed> {
        let words = words.to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&words);
        let limit = wanted.limit.clamp(1, MAX_CLIPBOARD_PAGE);
        let mut listed = Listed {
            total,
            ..Listed::default()
        };
        let mut step = ClipboardScan {
            kind: wanted.kind,
            source: wanted.source,
            after: None,
        };
        loop {
            let ClipboardStoreReply::Entries(entries) =
                self.call(ClipboardStoreCall::Scan(step.clone()))
            else {
                return None;
            };
            let Some(last) = entries.last() else {
                return Some(listed);
            };
            step.after = Some((last.last_used_at, last.id.clone()));
            for mut record in entries {
                let source = &record.source;
                let named = [&source.site_host, &source.site_title, &source.app];
                let found = named.into_iter().flatten().any(|name| has(name))
                    || record
                        .text
                        .take()
                        .and_then(|stored| Self::opened(key, &record, "text", stored))
                        .is_some_and(|text| std::str::from_utf8(&text).is_ok_and(has));
                if !found {
                    continue;
                }
                if listed.matching >= wanted.offset && listed.entries.len() < limit {
                    listed.entries.push(Self::shown(key, record));
                }
                listed.matching += 1;
            }
        }
    }

    /// One entry with its whole text.
    pub(super) fn get(&self, id: &str) -> Option<Entry> {
        let ClipboardStoreReply::Entry(Some(record)) =
            self.call(ClipboardStoreCall::Get { id: id.to_owned() })
        else {
            return None;
        };
        let mut record = *record;
        let key = match self.key() {
            Key::Open(key) => Some(key),
            _ => None,
        };
        let text = record
            .text
            .take()
            .and_then(|stored| Self::opened(key.as_deref(), &record, "text", stored))
            .and_then(|text| Some(std::str::from_utf8(&text).ok()?.to_owned()));
        Some(Entry { record, text })
    }

    /// A picture or its thumbnail, as the PNG it is, opened in memory only.
    pub(super) fn picture(&self, file: &str) -> Option<Vec<u8>> {
        let stored = self.files.read(
            file,
            MAX_CLIPBOARD_IMAGE_BYTES + SEALED_FILE.len() + SEAL_OVERHEAD,
        )?;
        let Some(sealed) = stored.strip_prefix(SEALED_FILE) else {
            // From before sealing, and only until the next start seals it.
            return (file.ends_with(".png") && stored.starts_with(PNG)).then_some(stored);
        };
        let Key::Open(key) = self.key() else {
            return None;
        };
        let mut picture = key.unseal(&place("file", file), sealed)?;
        Some(std::mem::take(&mut *picture))
    }

    /// Runs a call that removes entries, and deletes the files they had.
    pub(super) fn remove(&self, call: ClipboardStoreCall) -> bool {
        let _changing = self.changing();
        match self.call(call) {
            ClipboardStoreReply::Removed(files) => {
                self.files.remove(&files);
                true
            }
            _ => false,
        }
    }

    /// Forgets everything and the key with it, so whatever the disk still
    /// holds of it can never be opened. The next copy makes a new key.
    pub(super) fn forget_all(&self) -> bool {
        let _changing = self.changing();
        let ClipboardStoreReply::Removed(files) = self.call(ClipboardStoreCall::Reset) else {
            return false;
        };
        *self.held_key() = None;
        self.files.remove(&files);
        true
    }

    /// Brings files and rows back together after a crash, and seals what was
    /// kept before entries were.
    pub(super) fn tidy(&self) {
        let _changing = self.changing();
        // Without the list nothing is known to be an orphan.
        if let ClipboardStoreReply::Files(named) = self.call(ClipboardStoreCall::Files) {
            match self.files.sweep(&named) {
                Ok(missing) if !missing.is_empty() => {
                    if let ClipboardStoreReply::Removed(files) =
                        self.call(ClipboardStoreCall::ForgetFiles(missing))
                    {
                        self.files.remove(&files);
                    }
                }
                Ok(_) => {}
                Err(error) => note(format_args!("tidy failed: {}", error.kind())),
            }
        }
        self.seal_plain();
    }

    /// Nothing plain is let go of before its sealed form is safely stored. An
    /// entry that cannot be sealed now stays as it is, to be tried again.
    fn seal_plain(&self) {
        let (mut after, mut sealed, mut left) = (String::new(), 0_usize, 0_usize);
        while let ClipboardStoreReply::Entry(Some(entry)) =
            self.call(ClipboardStoreCall::Unsealed {
                after: std::mem::take(&mut after),
            })
        {
            after = entry.id.clone();
            let Some(key) = self.key_to_seal() else {
                note(format_args!("not sealed: no key"));
                return;
            };
            match self.seal_entry(&key, *entry) {
                Some(files) => {
                    self.files.shred(&files);
                    sealed += 1;
                }
                None => left += 1,
            }
        }
        if left > 0 {
            note(format_args!("not sealed: {left} entries"));
        }
        // What sealed rows replaced is still in the log until it is emptied,
        // and an earlier start may have been kept from doing so.
        if sealed > 0 || matches!(self.key(), Key::Open(_)) {
            let _ = self.call(ClipboardStoreCall::Settle);
        }
    }

    /// Returns the plain files the entry has let go of.
    fn seal_entry(&self, key: &ContentKey, entry: ClipboardRecord) -> Option<Vec<String>> {
        // Entries were named by the plain digest a new copy is named from.
        let hash = name_of(key, &unhex(&entry.hash)?);
        let text = if entry.is_image {
            let picture = self
                .files
                .read(entry.image_file.as_deref()?, MAX_CLIPBOARD_IMAGE_BYTES)?;
            let thumbnail = entry
                .thumb_file
                .as_deref()
                .and_then(|file| self.files.read(file, MAX_CLIPBOARD_IMAGE_BYTES));
            self.write_picture(
                key,
                &hash,
                &picture,
                thumbnail.as_deref().unwrap_or(&picture),
            )?;
            None
        } else {
            Some((
                key.seal(&place("text", &hash), entry.text.as_deref()?)?,
                key.seal(&place("preview", &hash), entry.preview.as_deref()?)?,
            ))
        };
        let sealed = ClipboardSealed {
            id: entry.id,
            hash,
            text,
        };
        match self.call(ClipboardStoreCall::Seal(Box::new(sealed))) {
            ClipboardStoreReply::Removed(files) => Some(files),
            _ => None,
        }
    }

    fn write_picture(
        &self,
        key: &ContentKey,
        hash: &str,
        picture: &[u8],
        thumbnail: &[u8],
    ) -> Option<()> {
        for (name, content) in [(image_file(hash), picture), (thumb_file(hash), thumbnail)] {
            let mut stored = SEALED_FILE.to_vec();
            stored.extend(key.seal(&place("file", &name), content)?);
            self.files.write(&name, &stored).ok()?;
        }
        Some(())
    }
}

/// The name of an entry whose content has this digest.
fn name_of(key: &ContentKey, digest: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut name = String::with_capacity(64);
    for byte in key.fingerprint(digest) {
        let _ = write!(name, "{byte:02x}");
    }
    name
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    if text.len() != 64 {
        return None;
    }
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(bytes)
}

#[cfg(any(target_os = "windows", test))]
mod keep {
    use sha2::{Digest, Sha256};
    use zephium_store::clipboard::{
        ClipboardContent, ClipboardInsert, ClipboardSource, MAX_CLIPBOARD_PREVIEW_BYTES,
        MAX_CLIPBOARD_TEXT_BYTES,
    };

    use super::super::picture::Picture;
    use super::super::source::Skip;
    use super::*;

    const MAX_PREVIEW_CHARS: usize = 400;

    /// Over the text with its line ends made alike, so a copy differing only
    /// in those is the same entry.
    pub(super) fn digest(text: &str) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"text\0");
        hash.update(text.replace("\r\n", "\n"));
        hash.finalize().into()
    }

    pub(super) fn preview(text: &str) -> String {
        let shown: String = text
            .trim_start()
            .chars()
            .map(|c| if c == '\0' { ' ' } else { c })
            .take(MAX_PREVIEW_CHARS)
            .collect();
        debug_assert!(shown.len() <= MAX_CLIPBOARD_PREVIEW_BYTES);
        shown
    }

    impl History {
        pub(in super::super) fn keep_text(
            &self,
            text: &str,
            source: ClipboardSource,
            at: i64,
        ) -> Result<(), Skip> {
            if text.is_empty() {
                return Err(Skip::Empty);
            }
            if text.len() > MAX_CLIPBOARD_TEXT_BYTES {
                return Err(Skip::TooLarge);
            }
            let _changing = self.changing();
            let key = self.key_to_seal().ok_or(Skip::Locked)?;
            let hash = name_of(&key, &digest(text));
            let sealed = |part, content: &str| {
                key.seal(&place(part, &hash), content.as_bytes())
                    .ok_or(Skip::Store)
            };
            let content = ClipboardContent::Text {
                text: sealed("text", text)?,
                preview: sealed("preview", &preview(text))?,
                chars: text.chars().count() as i64,
                lines: text.lines().count().max(1) as i64,
                bytes: text.len() as i64,
            };
            self.insert(ClipboardInsert {
                hash,
                content,
                source,
                at,
            })
        }

        pub(in super::super) fn keep_picture(
            &self,
            picture: &Picture,
            source: ClipboardSource,
            at: i64,
        ) -> Result<(), Skip> {
            let _changing = self.changing();
            let key = self.key_to_seal().ok_or(Skip::Locked)?;
            let hash = name_of(&key, &picture.digest);
            // Files of an entry that is not taken stay for the next start's
            // tidying: an older entry may name the same ones.
            self.write_picture(&key, &hash, &picture.png, &picture.thumbnail)
                .ok_or(Skip::Store)?;
            self.insert(ClipboardInsert {
                hash,
                content: ClipboardContent::Image {
                    byte_size: (picture.png.len() + picture.thumbnail.len()) as i64,
                    width: picture.width,
                    height: picture.height,
                },
                source,
                at,
            })
        }

        fn insert(&self, entry: ClipboardInsert) -> Result<(), Skip> {
            match self.call(ClipboardStoreCall::Insert(Box::new(entry))) {
                ClipboardStoreReply::Removed(files) => {
                    self.files.remove(&files);
                    Ok(())
                }
                _ => Err(Skip::Store),
            }
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
#[path = "history_tests.rs"]
mod tests;
