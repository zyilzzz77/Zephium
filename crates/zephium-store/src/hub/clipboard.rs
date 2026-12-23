//! Clipboard history: one application-wide list of copied text and pictures.
//!
//! What was copied is sealed before it gets here and opened after it leaves:
//! this list keeps bytes it cannot read, beside what the interface sorts and
//! filters by. Text lives in its row. A picture and its thumbnail are files
//! beside the database (`clipboard_files.rs`) that the row names; every call
//! that removes rows returns the names it let go of. The list never holds a
//! private copy: that is decided before anything reaches the store.
//!
//! Entries from before sealing are marked as such, and served as they are
//! until the application has sealed them.

use rusqlite::{params, OptionalExtension, Row, ToSql};

use super::Hub;

/// Most entries kept without a pin.
pub const MAX_CLIPBOARD_UNPINNED: usize = 200;
/// Most pinned entries; pins are never removed to make room.
pub const MAX_CLIPBOARD_PINNED: usize = 500;
/// Most bytes the entries without a pin may take, text and pictures together.
pub const MAX_CLIPBOARD_BYTES: i64 = 500 * 1024 * 1024;
/// Largest copied text, in UTF-8 bytes.
pub const MAX_CLIPBOARD_TEXT_BYTES: usize = 1024 * 1024;
/// Largest stored picture, in PNG bytes.
pub const MAX_CLIPBOARD_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// Entries one call lists at most.
pub const MAX_CLIPBOARD_PAGE: usize = 100;
/// Most a preview takes, sealed or not.
pub const MAX_CLIPBOARD_PREVIEW_BYTES: usize = 1600;

/// Most sealing may add to a text or a preview.
const SEALING: usize = 64;
/// Entries one step of a scan reads, and the bytes of text it stops after.
const SCAN_ENTRIES: usize = 64;
const SCAN_BYTES: usize = 8 * 1024 * 1024;
const MAX_KEY_BYTES: usize = 4096;

/// What was copied, sealed by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardContent {
    Text {
        text: Vec<u8>,
        preview: Vec<u8>,
        chars: i64,
        lines: i64,
        /// Of the text itself.
        bytes: i64,
    },
    Image {
        /// PNG bytes on disk plus the thumbnail's.
        byte_size: i64,
        width: u32,
        height: u32,
    },
}

/// Where it was copied, as far as the person lets it be recorded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardSource {
    /// `zephium`, `windows` or `unknown`; absent when sources are not recorded.
    pub kind: Option<String>,
    pub app: Option<String>,
    pub app_exe: Option<String>,
    pub site_host: Option<String>,
    pub site_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardInsert {
    /// 64 lowercase hexadecimal digits, the same for the same content. They
    /// are keyed, so that they give away nothing about it.
    pub hash: String,
    pub content: ClipboardContent,
    pub source: ClipboardSource,
    /// Unix milliseconds.
    pub at: i64,
}

/// One entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardRecord {
    pub id: String,
    pub hash: String,
    /// Whether what was copied is sealed; not so for an entry from before
    /// that is still to be.
    pub sealed: bool,
    pub is_image: bool,
    pub preview: Option<Vec<u8>>,
    /// The whole text, where the call says it brings it along.
    pub text: Option<Vec<u8>>,
    pub image_file: Option<String>,
    pub thumb_file: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub chars: Option<i64>,
    pub lines: Option<i64>,
    pub byte_size: i64,
    pub source: ClipboardSource,
    pub pinned: bool,
    pub created_at: i64,
    pub last_used_at: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClipboardKindFilter {
    #[default]
    All,
    Text,
    Image,
    Pinned,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClipboardSourceFilter {
    #[default]
    All,
    Zephium,
    Windows,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClipboardQuery {
    pub kind: ClipboardKindFilter,
    pub source: ClipboardSourceFilter,
    pub offset: usize,
    pub limit: usize,
}

/// One step through the entries with their whole texts, in the order of a
/// list. Only the caller can read them, so only it can search them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardScan {
    pub kind: ClipboardKindFilter,
    pub source: ClipboardSourceFilter,
    /// When the last entry of the step before was last used, and its id.
    pub after: Option<(i64, String)>,
}

/// An entry from before sealing, as it is to be kept from now on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardSealed {
    pub id: String,
    pub hash: String,
    /// The sealed text and preview; none for a picture, whose sealed files
    /// are already written under the names of `hash`.
    pub text: Option<(Vec<u8>, Vec<u8>)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardPage {
    pub items: Vec<ClipboardRecord>,
    /// Entries matching the query, listed or not.
    pub matching: usize,
    /// Entries in the whole history.
    pub total: usize,
}

/// Names of the sealed files an entry owns.
pub fn image_file(hash: &str) -> String {
    format!("{hash}.sealed")
}
pub fn thumb_file(hash: &str) -> String {
    format!("{hash}.thumb.sealed")
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn label(value: Option<&String>, max: usize) -> bool {
    value.is_none_or(|value| {
        !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
    })
}

impl ClipboardSource {
    fn admissible(&self) -> bool {
        self.kind
            .as_deref()
            .is_none_or(|kind| matches!(kind, "zephium" | "windows" | "unknown"))
            && label(self.app.as_ref(), 256)
            && label(self.app_exe.as_ref(), 256)
            // A name, never a path or an address with one.
            && [&self.app_exe, &self.site_host]
                .into_iter()
                .flatten()
                .all(|name| !name.contains(['/', '\\', '?', '#', '@']))
            && label(self.site_host.as_ref(), 300)
            && label(self.site_title.as_ref(), 512)
    }
}

const COLUMNS: &str = "id, kind, text_preview, image_path, thumb_path, width, height, char_count,
    line_count, byte_size, source_kind, source_app, source_app_exe, source_site_host,
    source_site_title, pinned, created_at, last_used_at, content_hash, sealed";
/// Where a call that asks for `text_content` as well finds it.
const TEXT_COLUMN: usize = 20;

fn record(row: &Row<'_>) -> rusqlite::Result<ClipboardRecord> {
    Ok(ClipboardRecord {
        id: row.get(0)?,
        hash: row.get(18)?,
        sealed: row.get(19)?,
        is_image: row.get::<_, String>(1)? == "image",
        preview: row.get(2)?,
        text: None,
        image_file: row.get(3)?,
        thumb_file: row.get(4)?,
        width: row.get(5)?,
        height: row.get(6)?,
        chars: row.get(7)?,
        lines: row.get(8)?,
        byte_size: row.get(9)?,
        source: ClipboardSource {
            kind: row.get(10)?,
            app: row.get(11)?,
            app_exe: row.get(12)?,
            site_host: row.get(13)?,
            site_title: row.get(14)?,
        },
        pinned: row.get(15)?,
        created_at: row.get(16)?,
        last_used_at: row.get(17)?,
    })
}

fn whole_record(row: &Row<'_>) -> rusqlite::Result<ClipboardRecord> {
    let mut entry = record(row)?;
    entry.text = row.get(TEXT_COLUMN)?;
    Ok(entry)
}

/// The entries a filter lets through, as a condition of fixed text.
fn condition(kind: ClipboardKindFilter, source: ClipboardSourceFilter) -> String {
    let kind = match kind {
        ClipboardKindFilter::All => "1",
        ClipboardKindFilter::Text => "kind = 'text'",
        ClipboardKindFilter::Image => "kind = 'image'",
        ClipboardKindFilter::Pinned => "pinned = 1",
    };
    let source = match source {
        ClipboardSourceFilter::All => "1",
        ClipboardSourceFilter::Zephium => "source_kind = 'zephium'",
        ClipboardSourceFilter::Windows => "source_kind = 'windows'",
    };
    format!("{kind} AND {source}")
}

fn removed_files(
    tx: &rusqlite::Transaction<'_>,
    condition: &str,
    values: &[&dyn ToSql],
) -> rusqlite::Result<Vec<String>> {
    let mut statement = tx.prepare(&format!(
        "DELETE FROM clipboard_history WHERE {condition} RETURNING image_path, thumb_path"
    ))?;
    let rows = statement.query_map(values, |row| {
        Ok([
            row.get::<_, Option<String>>(0)?,
            row.get::<_, Option<String>>(1)?,
        ])
    })?;
    let mut files = Vec::new();
    for row in rows {
        files.extend(row?.into_iter().flatten());
    }
    Ok(files)
}

/// Drops the oldest entries without a pin until both limits hold.
fn trim(
    tx: &rusqlite::Transaction<'_>,
    max_items: usize,
    max_bytes: i64,
) -> rusqlite::Result<Vec<String>> {
    // The newest entry always stays: it is what the person just copied, and
    // one entry is far below the byte limit.
    removed_files(
        tx,
        "id IN (
             SELECT id FROM (
                 SELECT id,
                        row_number() OVER newest AS place,
                        sum(byte_size) OVER newest AS running
                 FROM clipboard_history WHERE pinned = 0
                 WINDOW newest AS (ORDER BY last_used_at DESC, id DESC
                                   ROWS UNBOUNDED PRECEDING))
             WHERE place > ?1 OR (place > 1 AND running > ?2))",
        &[&(max_items as i64), &max_bytes],
    )
}

impl Hub {
    /// Adds an entry, or moves the one with the same content to the top,
    /// keeping where and when it was first copied. Returns the files of the
    /// entries that made room; None when it was refused.
    pub(crate) fn clipboard_insert(
        &mut self,
        entry: &ClipboardInsert,
    ) -> rusqlite::Result<Option<Vec<String>>> {
        if self.recovery_required.is_some()
            || !valid_hash(&entry.hash)
            || !entry.source.admissible()
            || entry.at < 0
        {
            return Ok(None);
        }
        let (kind, text, shown, width, height, chars, lines, size) = match &entry.content {
            ClipboardContent::Text {
                text,
                preview,
                chars,
                lines,
                bytes,
            } => {
                if text.is_empty()
                    || text.len() > MAX_CLIPBOARD_TEXT_BYTES + SEALING
                    || preview.len() > MAX_CLIPBOARD_PREVIEW_BYTES + SEALING
                    || !(1..=MAX_CLIPBOARD_TEXT_BYTES as i64).contains(bytes)
                    || *chars < 1
                    || *lines < 1
                {
                    return Ok(None);
                }
                (
                    "text",
                    Some(text),
                    Some(preview),
                    None,
                    None,
                    Some(*chars),
                    Some(*lines),
                    *bytes,
                )
            }
            ClipboardContent::Image {
                byte_size,
                width,
                height,
            } => {
                if *byte_size <= 0 || *width == 0 || *height == 0 {
                    return Ok(None);
                }
                (
                    "image",
                    None,
                    None,
                    Some(i64::from(*width)),
                    Some(i64::from(*height)),
                    None,
                    None,
                    *byte_size,
                )
            }
        };
        let image = kind == "image";
        let tx = self.meta.transaction()?;
        tx.execute(
            "INSERT INTO clipboard_history (
                 id, kind, sealed, text_content, text_preview, image_path, thumb_path, width,
                 height, char_count, line_count, byte_size, content_hash, source_kind,
                 source_app, source_app_exe, source_site_host, source_site_title, pinned,
                 created_at, last_used_at)
             VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, 0, ?18, ?18)
             ON CONFLICT(content_hash) DO UPDATE SET
                 last_used_at = max(last_used_at, excluded.last_used_at)",
            params![
                zephium_core::ids::ItemId::generate().to_string(),
                kind,
                text,
                shown,
                image.then(|| image_file(&entry.hash)),
                image.then(|| thumb_file(&entry.hash)),
                width,
                height,
                chars,
                lines,
                size,
                entry.hash,
                entry.source.kind,
                entry.source.app,
                entry.source.app_exe,
                entry.source.site_host,
                entry.source.site_title,
                entry.at,
            ],
        )?;
        let removed = trim(&tx, MAX_CLIPBOARD_UNPINNED, MAX_CLIPBOARD_BYTES)?;
        tx.commit()?;
        Ok(Some(removed))
    }

    pub(crate) fn clipboard_list(&self, query: &ClipboardQuery) -> rusqlite::Result<ClipboardPage> {
        let total: i64 =
            self.meta
                .query_row("SELECT count(*) FROM clipboard_history", [], |row| {
                    row.get(0)
                })?;
        let condition = condition(query.kind, query.source);
        let matching: i64 = self.meta.query_row(
            &format!("SELECT count(*) FROM clipboard_history WHERE {condition}"),
            [],
            |row| row.get(0),
        )?;
        let mut statement = self.meta.prepare(&format!(
            "SELECT {COLUMNS} FROM clipboard_history WHERE {condition}
             ORDER BY last_used_at DESC, id DESC LIMIT ?1 OFFSET ?2"
        ))?;
        let items = statement
            .query_map(
                params![
                    query.limit.clamp(1, MAX_CLIPBOARD_PAGE) as i64,
                    i64::try_from(query.offset).unwrap_or(i64::MAX)
                ],
                record,
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ClipboardPage {
            items,
            matching: matching as usize,
            total: total as usize,
        })
    }

    /// The next entries with their whole texts; none when all were read.
    pub(crate) fn clipboard_scan(
        &self,
        step: &ClipboardScan,
    ) -> rusqlite::Result<Vec<ClipboardRecord>> {
        let condition = condition(step.kind, step.source);
        let mut statement = self.meta.prepare(&format!(
            "SELECT {COLUMNS}, text_content FROM clipboard_history
             WHERE {condition} AND (?1 IS NULL OR (last_used_at, id) < (?1, ?2))
             ORDER BY last_used_at DESC, id DESC LIMIT ?3"
        ))?;
        let (at, id) = step.after.clone().unzip();
        let mut rows = statement.query(params![at, id, SCAN_ENTRIES as i64])?;
        let (mut entries, mut bytes) = (Vec::new(), 0);
        while let Some(row) = rows.next()? {
            let entry = whole_record(row)?;
            bytes += entry.text.as_ref().map_or(0, Vec::len);
            entries.push(entry);
            if bytes >= SCAN_BYTES {
                break;
            }
        }
        Ok(entries)
    }

    /// One entry with its whole text.
    pub(crate) fn clipboard_get(&self, id: &str) -> rusqlite::Result<Option<ClipboardRecord>> {
        self.meta
            .query_row(
                &format!("SELECT {COLUMNS}, text_content FROM clipboard_history WHERE id = ?1"),
                [id],
                whole_record,
            )
            .optional()
    }

    /// The first entry after `after`, by id, that is still to be sealed.
    pub(crate) fn clipboard_unsealed(
        &self,
        after: &str,
    ) -> rusqlite::Result<Option<ClipboardRecord>> {
        self.meta
            .query_row(
                &format!(
                    "SELECT {COLUMNS}, text_content FROM clipboard_history
                     WHERE sealed = 0 AND id > ?1 ORDER BY id LIMIT 1"
                ),
                [after],
                whole_record,
            )
            .optional()
    }

    /// Puts the sealed form of an entry from before in its place, and returns
    /// the files it no longer names. Copied again and sealed in the meantime,
    /// both become one, first copied when and where the older was. None when
    /// it was refused; an entry that is gone names nothing.
    pub(crate) fn clipboard_seal(
        &mut self,
        entry: &ClipboardSealed,
    ) -> rusqlite::Result<Option<Vec<String>>> {
        let too_long = entry.text.as_ref().is_some_and(|(text, preview)| {
            text.is_empty()
                || text.len() > MAX_CLIPBOARD_TEXT_BYTES + SEALING
                || preview.len() > MAX_CLIPBOARD_PREVIEW_BYTES + SEALING
        });
        if self.recovery_required.is_some() || !valid_hash(&entry.hash) || too_long {
            return Ok(None);
        }
        let tx = self.meta.transaction()?;
        let Some((image, thumb)) = tx
            .query_row(
                "SELECT image_path, thumb_path FROM clipboard_history
                 WHERE id = ?1 AND sealed = 0 AND (kind = 'text') = ?2",
                params![entry.id, entry.text.is_some()],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(Some(Vec::new()));
        };
        let again = tx.execute(
            "UPDATE clipboard_history AS kept
             SET created_at = min(kept.created_at, old.created_at),
                 last_used_at = max(kept.last_used_at, old.last_used_at),
                 pinned = max(kept.pinned, old.pinned),
                 source_kind = old.source_kind, source_app = old.source_app,
                 source_app_exe = old.source_app_exe, source_site_host = old.source_site_host,
                 source_site_title = old.source_site_title
             FROM clipboard_history AS old
             WHERE old.id = ?1 AND kept.content_hash = ?2 AND kept.id <> ?1",
            params![entry.id, entry.hash],
        )?;
        if again > 0 {
            tx.execute("DELETE FROM clipboard_history WHERE id = ?1", [&entry.id])?;
        } else {
            let (text, preview) = entry.text.as_ref().map(|(a, b)| (a, b)).unzip();
            tx.execute(
                "UPDATE clipboard_history
                 SET sealed = 1, content_hash = ?2, text_content = ?3, text_preview = ?4,
                     image_path = ?5, thumb_path = ?6
                 WHERE id = ?1",
                params![
                    entry.id,
                    entry.hash,
                    text,
                    preview,
                    image.is_some().then(|| image_file(&entry.hash)),
                    thumb.is_some().then(|| thumb_file(&entry.hash)),
                ],
            )?;
        }
        tx.commit()?;
        Ok(Some(image.into_iter().chain(thumb).collect()))
    }

    /// The key entries are sealed with, as the system sealed it in turn.
    pub(crate) fn clipboard_key(&self) -> rusqlite::Result<Option<Vec<u8>>> {
        self.meta
            .query_row("SELECT kept FROM clipboard_key WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()
    }

    /// Keeps a new key, unless there is one: entries may already need it.
    pub(crate) fn clipboard_keep_key(&mut self, kept: &[u8]) -> rusqlite::Result<bool> {
        if self.recovery_required.is_some() || kept.is_empty() || kept.len() > MAX_KEY_BYTES {
            return Ok(false);
        }
        Ok(self.meta.execute(
            "INSERT INTO clipboard_key (id, kept) VALUES (1, ?1) ON CONFLICT(id) DO NOTHING",
            [kept],
        )? > 0)
    }

    /// Forgets every entry together with the key: whatever is left of them on
    /// the disk can never be opened again.
    pub(crate) fn clipboard_reset(&mut self) -> rusqlite::Result<Vec<String>> {
        if self.recovery_required.is_some() {
            return Ok(Vec::new());
        }
        let tx = self.meta.transaction()?;
        let files = removed_files(&tx, "1", &[])?;
        tx.execute("DELETE FROM clipboard_key", [])?;
        tx.commit()?;
        self.clipboard_settle();
        Ok(files)
    }

    /// Writes what the log still holds into the database and empties it, so
    /// nothing replaced lingers there. A reader in the way puts it off to the
    /// next time.
    pub(crate) fn clipboard_settle(&self) {
        let _ = super::session::checkpoint_session_backup(&self.meta);
    }

    /// Moves a reused entry to the top; nothing else about it changes.
    pub(crate) fn clipboard_touch(&mut self, id: &str, at: i64) -> rusqlite::Result<bool> {
        if self.recovery_required.is_some() {
            return Ok(false);
        }
        Ok(self.meta.execute(
            "UPDATE clipboard_history SET last_used_at = max(last_used_at, ?2) WHERE id = ?1",
            params![id, at],
        )? > 0)
    }

    pub(crate) fn clipboard_pin(&mut self, id: &str, pinned: bool) -> rusqlite::Result<bool> {
        if self.recovery_required.is_some() {
            return Ok(false);
        }
        Ok(self.meta.execute(
            "UPDATE clipboard_history SET pinned = ?2 WHERE id = ?1
                 AND (?2 = 0 OR (SELECT count(*) FROM clipboard_history WHERE pinned = 1) < ?3)",
            params![id, pinned, MAX_CLIPBOARD_PINNED as i64],
        )? > 0)
    }

    /// Removes one entry, pinned or not.
    pub(crate) fn clipboard_delete(&mut self, id: &str) -> rusqlite::Result<Vec<String>> {
        self.clipboard_remove("id = ?1", &[&id])
    }

    pub(crate) fn clipboard_clear(&mut self, pinned_too: bool) -> rusqlite::Result<Vec<String>> {
        self.clipboard_remove("pinned = 0 OR ?1", &[&pinned_too])
    }

    /// Forgets the entries without a pin last used before `before`.
    pub(crate) fn clipboard_expire(&mut self, before: i64) -> rusqlite::Result<Vec<String>> {
        self.clipboard_remove("pinned = 0 AND last_used_at < ?1", &[&before])
    }

    /// Forgets the entries whose picture is no longer on disk, and returns
    /// what else they named.
    pub(crate) fn clipboard_forget_files(
        &mut self,
        files: &[String],
    ) -> rusqlite::Result<Vec<String>> {
        let mut named = Vec::new();
        for file in files {
            named.extend(self.clipboard_remove("image_path = ?1", &[file])?);
        }
        Ok(named)
    }

    fn clipboard_remove(
        &mut self,
        condition: &str,
        values: &[&dyn ToSql],
    ) -> rusqlite::Result<Vec<String>> {
        if self.recovery_required.is_some() {
            return Ok(Vec::new());
        }
        let tx = self.meta.transaction()?;
        let files = removed_files(&tx, condition, values)?;
        tx.commit()?;
        Ok(files)
    }

    /// Every file an entry names.
    pub(crate) fn clipboard_files(&self) -> rusqlite::Result<Vec<String>> {
        let mut statement = self.meta.prepare(
            "SELECT image_path FROM clipboard_history WHERE image_path IS NOT NULL
             UNION ALL
             SELECT thumb_path FROM clipboard_history WHERE thumb_path IS NOT NULL",
        )?;
        let files = statement.query_map([], |row| row.get(0))?.collect();
        files
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(seed: u32) -> String {
        format!("{seed:064x}")
    }

    fn source(kind: &str, app: &str, host: Option<&str>, title: Option<&str>) -> ClipboardSource {
        ClipboardSource {
            kind: Some(kind.into()),
            app: Some(app.into()),
            app_exe: (kind == "windows").then(|| format!("{app}.exe")),
            site_host: host.map(Into::into),
            site_title: title.map(Into::into),
        }
    }

    /// The store cannot tell sealed bytes from others, so `body` stands in.
    fn text(seed: u32, body: &str, source: ClipboardSource) -> ClipboardInsert {
        ClipboardInsert {
            hash: hash(seed),
            content: ClipboardContent::Text {
                text: body.into(),
                preview: body.chars().take(8).collect::<String>().into(),
                chars: body.chars().count() as i64,
                lines: body.lines().count() as i64,
                bytes: body.len() as i64,
            },
            source,
            at: i64::from(seed) * 1000,
        }
    }

    /// An entry as META v35 left it: plain, under the hash of its content.
    fn plain(hub: &Hub, seed: u32, body: Option<&str>, pinned: bool, at: (i64, i64)) -> String {
        let id = zephium_core::ids::ItemId::generate().to_string();
        let picture = body.is_none();
        hub.meta
            .execute(
                "INSERT INTO clipboard_history (id, kind, sealed, text_content, text_preview,
                     image_path, thumb_path, width, height, byte_size, content_hash, source_kind,
                     source_app, pinned, created_at, last_used_at)
                 VALUES (?1, ?2, 0, CAST(?3 AS BLOB), CAST(?3 AS BLOB), ?4, ?5, ?6, ?6, 9, ?7,
                     'windows', 'Notepad', ?8, ?9, ?10)",
                params![
                    id,
                    if picture { "image" } else { "text" },
                    body,
                    picture.then(|| format!("{}.png", hash(seed))),
                    picture.then(|| format!("{}.thumb.png", hash(seed))),
                    picture.then_some(4),
                    hash(seed),
                    pinned,
                    at.0,
                    at.1,
                ],
            )
            .unwrap();
        id
    }

    fn image(seed: u32, byte_size: i64) -> ClipboardInsert {
        ClipboardInsert {
            hash: hash(seed),
            content: ClipboardContent::Image {
                byte_size,
                width: 1920,
                height: 1080,
            },
            source: ClipboardSource::default(),
            at: i64::from(seed) * 1000,
        }
    }

    fn list(hub: &Hub, query: ClipboardQuery) -> ClipboardPage {
        hub.clipboard_list(&ClipboardQuery {
            limit: MAX_CLIPBOARD_PAGE,
            ..query
        })
        .unwrap()
    }

    fn previews(hub: &Hub, query: ClipboardQuery) -> Vec<String> {
        list(hub, query)
            .items
            .into_iter()
            .map(|item| {
                item.preview
                    .map_or("image".into(), |shown| String::from_utf8(shown).unwrap())
            })
            .collect()
    }

    #[test]
    fn copying_the_same_again_moves_it_up_and_keeps_where_it_came_from() {
        let mut hub = Hub::in_memory().unwrap();
        let first = source("windows", "Notepad", None, None);
        hub.clipboard_insert(&text(1, "one", first.clone()))
            .unwrap()
            .unwrap();
        hub.clipboard_insert(&text(2, "two", ClipboardSource::default()))
            .unwrap()
            .unwrap();
        let mut again = text(1, "one", source("zephium", "Zephium", Some("a.test"), None));
        again.at = 9_000;
        hub.clipboard_insert(&again).unwrap().unwrap();

        let page = list(&hub, ClipboardQuery::default());
        assert_eq!(page.total, 2);
        assert_eq!(page.items[0].preview.as_deref(), Some(&b"one"[..]));
        assert!(page.items[0].sealed && page.items[0].text.is_none());
        assert_eq!(page.items[0].source, first);
        assert_eq!(page.items[0].created_at, 1_000);
        assert_eq!(page.items[0].last_used_at, 9_000);

        // Reusing one from the history changes only when it was last used.
        let two = page.items[1].clone();
        assert!(hub.clipboard_touch(&two.id, 12_000).unwrap());
        let top = list(&hub, ClipboardQuery::default()).items.remove(0);
        assert_eq!(
            top,
            ClipboardRecord {
                last_used_at: 12_000,
                ..two
            }
        );
    }

    #[test]
    fn a_scan_reads_every_entry_once_in_the_order_of_the_list() {
        let mut hub = Hub::in_memory().unwrap();
        let long = "x".repeat(MAX_CLIPBOARD_TEXT_BYTES);
        for seed in 1..=90 {
            // Many at the same moment, and some that fill a step alone.
            let body = if seed % 9 == 0 { &long } else { "teks" };
            let mut entry = text(seed, body, source("windows", "A", None, None));
            entry.at = i64::from(seed / 5);
            hub.clipboard_insert(&entry).unwrap().unwrap();
        }
        hub.clipboard_insert(&image(91, 5)).unwrap().unwrap();
        let read = |kind, source| {
            let mut step = ClipboardScan {
                kind,
                source,
                after: None,
            };
            let (mut ids, mut steps) = (Vec::new(), 0);
            loop {
                let entries = hub.clipboard_scan(&step).unwrap();
                let Some(last) = entries.last() else {
                    return (ids, steps);
                };
                let bytes: usize = entries
                    .iter()
                    .filter_map(|e| e.text.as_ref())
                    .map(Vec::len)
                    .sum();
                assert!(bytes < SCAN_BYTES + MAX_CLIPBOARD_TEXT_BYTES);
                step.after = Some((last.last_used_at, last.id.clone()));
                ids.extend(entries.into_iter().map(|entry| entry.id));
                steps += 1;
            }
        };
        let listed: Vec<String> = (0..2)
            .flat_map(|page| {
                let query = ClipboardQuery {
                    offset: page * MAX_CLIPBOARD_PAGE,
                    limit: MAX_CLIPBOARD_PAGE,
                    ..Default::default()
                };
                hub.clipboard_list(&query).unwrap().items
            })
            .map(|item| item.id)
            .collect();
        let (all, steps) = read(ClipboardKindFilter::All, ClipboardSourceFilter::All);
        assert_eq!(all, listed);
        assert!(steps >= 2);
        assert_eq!(
            read(ClipboardKindFilter::Image, ClipboardSourceFilter::All)
                .0
                .len(),
            1
        );
        assert_eq!(
            read(ClipboardKindFilter::Text, ClipboardSourceFilter::Windows)
                .0
                .len(),
            90
        );
        assert!(
            read(ClipboardKindFilter::Pinned, ClipboardSourceFilter::All)
                .0
                .is_empty()
        );
    }

    #[test]
    fn an_entry_from_before_is_sealed_in_its_place() {
        let mut hub = Hub::in_memory().unwrap();
        let note = plain(&hub, 1, Some("catatan"), true, (5, 9));
        let shot = plain(&hub, 2, None, false, (6, 6));
        let next = |hub: &Hub, after: &str| hub.clipboard_unsealed(after).unwrap();
        let (first, second) = if note < shot {
            (&note, &shot)
        } else {
            (&shot, &note)
        };
        assert_eq!(&next(&hub, "").unwrap().id, first);
        assert_eq!(&next(&hub, first).unwrap().id, second);
        assert_eq!(next(&hub, second), None);
        let before = hub.clipboard_get(&note).unwrap().unwrap();
        assert_eq!(before.text.as_deref(), Some(&b"catatan"[..]));

        let sealed = ClipboardSealed {
            id: note.clone(),
            hash: hash(11),
            text: Some((b"sealed text".to_vec(), b"sealed preview".to_vec())),
        };
        assert_eq!(hub.clipboard_seal(&sealed).unwrap(), Some(Vec::new()));
        let kept = hub.clipboard_get(&note).unwrap().unwrap();
        assert_eq!(
            kept,
            ClipboardRecord {
                hash: hash(11),
                sealed: true,
                text: Some(b"sealed text".to_vec()),
                preview: Some(b"sealed preview".to_vec()),
                ..before
            }
        );
        // Once sealed it is not sealed again.
        assert_eq!(hub.clipboard_seal(&sealed).unwrap(), Some(Vec::new()));

        let picture = |hash: String| ClipboardSealed {
            id: shot.clone(),
            hash,
            text: None,
        };
        let let_go = hub.clipboard_seal(&picture(hash(12))).unwrap().unwrap();
        assert_eq!(
            let_go,
            [format!("{}.png", hash(2)), format!("{}.thumb.png", hash(2))]
        );
        assert_eq!(
            hub.clipboard_files().unwrap(),
            [image_file(&hash(12)), thumb_file(&hash(12))]
        );
        assert_eq!(next(&hub, ""), None);
        assert_eq!(list(&hub, Default::default()).total, 2);
    }

    #[test]
    fn an_entry_copied_again_before_it_was_sealed_stays_one() {
        let mut hub = Hub::in_memory().unwrap();
        let old = plain(&hub, 1, Some("catatan"), true, (5, 9));
        let newer = text(7, "catatan", source("zephium", "Zephium", None, None));
        hub.clipboard_insert(&newer).unwrap().unwrap();
        let sealed = ClipboardSealed {
            id: old,
            hash: hash(7),
            text: Some((b"x".to_vec(), b"x".to_vec())),
        };
        assert_eq!(hub.clipboard_seal(&sealed).unwrap(), Some(Vec::new()));
        let entry = list(&hub, Default::default()).items.remove(0);
        assert_eq!((entry.created_at, entry.last_used_at), (5, 7_000));
        assert!(entry.pinned && entry.sealed);
        assert_eq!(entry.source.app.as_deref(), Some("Notepad"));
        assert_eq!(list(&hub, Default::default()).total, 1);
    }

    #[test]
    fn a_key_is_kept_once_and_goes_with_everything_it_sealed() {
        let mut hub = Hub::in_memory().unwrap();
        assert_eq!(hub.clipboard_key().unwrap(), None);
        assert!(!hub.clipboard_keep_key(b"").unwrap());
        assert!(!hub.clipboard_keep_key(&[0; MAX_KEY_BYTES + 1]).unwrap());
        assert!(hub.clipboard_keep_key(b"first").unwrap());
        assert!(!hub.clipboard_keep_key(b"second").unwrap());
        assert_eq!(hub.clipboard_key().unwrap(), Some(b"first".to_vec()));
        hub.clipboard_insert(&image(1, 5)).unwrap().unwrap();
        let pinned = list(&hub, Default::default()).items.remove(0);
        hub.clipboard_pin(&pinned.id, true).unwrap();
        // Clearing the list leaves the key; starting over takes both.
        hub.clipboard_clear(true).unwrap();
        assert_eq!(hub.clipboard_key().unwrap(), Some(b"first".to_vec()));
        hub.clipboard_insert(&image(1, 5)).unwrap().unwrap();
        let files = hub.clipboard_reset().unwrap();
        assert_eq!(files, [image_file(&hash(1)), thumb_file(&hash(1))]);
        assert_eq!(hub.clipboard_key().unwrap(), None);
        assert_eq!(list(&hub, Default::default()).total, 0);
        assert!(hub.clipboard_keep_key(b"second").unwrap());
    }

    #[test]
    fn a_source_is_filtered_by_where_it_was() {
        let mut hub = Hub::in_memory().unwrap();
        for (seed, kind) in [(1, "zephium"), (2, "windows"), (3, "unknown")] {
            hub.clipboard_insert(&text(seed, kind, source(kind, "A", None, None)))
                .unwrap()
                .unwrap();
        }
        let by = |source| {
            previews(
                &hub,
                ClipboardQuery {
                    source,
                    ..ClipboardQuery::default()
                },
            )
        };
        assert_eq!(by(ClipboardSourceFilter::Zephium), ["zephium"]);
        assert_eq!(by(ClipboardSourceFilter::Windows), ["windows"]);
        assert_eq!(by(ClipboardSourceFilter::All).len(), 3);
    }

    #[test]
    fn filters_and_pages_cover_the_history_once() {
        let mut hub = Hub::in_memory().unwrap();
        for seed in 1..=5 {
            hub.clipboard_insert(&text(seed, &format!("t{seed}"), Default::default()))
                .unwrap()
                .unwrap();
        }
        hub.clipboard_insert(&image(6, 10)).unwrap().unwrap();
        let of = |kind| {
            previews(
                &hub,
                ClipboardQuery {
                    kind,
                    ..Default::default()
                },
            )
        };
        assert_eq!(of(ClipboardKindFilter::Image), ["image"]);
        assert_eq!(of(ClipboardKindFilter::Text).len(), 5);
        assert!(of(ClipboardKindFilter::Pinned).is_empty());
        let page = hub
            .clipboard_list(&ClipboardQuery {
                offset: 4,
                limit: 4,
                ..Default::default()
            })
            .unwrap();
        assert_eq!((page.matching, page.items.len()), (6, 2));
    }

    #[test]
    fn the_oldest_entries_without_a_pin_make_room() {
        let mut hub = Hub::in_memory().unwrap();
        hub.clipboard_insert(&image(1, 100)).unwrap().unwrap();
        let pinned = list(&hub, Default::default()).items.remove(0);
        assert!(hub.clipboard_pin(&pinned.id, true).unwrap());
        hub.clipboard_insert(&image(2, 100)).unwrap().unwrap();
        let mut removed = Vec::new();
        for seed in 3..=(MAX_CLIPBOARD_UNPINNED as u32 + 2) {
            removed.extend(
                hub.clipboard_insert(&text(seed, "x", Default::default()))
                    .unwrap()
                    .unwrap(),
            );
        }
        // The picture without a pin was the 201st, and its files are named.
        assert_eq!(removed, [image_file(&hash(2)), thumb_file(&hash(2))]);
        let page = list(&hub, Default::default());
        assert_eq!(page.total, MAX_CLIPBOARD_UNPINNED + 1);
        assert_eq!(
            hub.clipboard_files().unwrap(),
            [image_file(&hash(1)), thumb_file(&hash(1))]
        );
    }

    #[test]
    fn entries_without_a_pin_stay_within_the_byte_limit() {
        let mut hub = Hub::in_memory().unwrap();
        let big = MAX_CLIPBOARD_BYTES / 2;
        for seed in 1..=2 {
            assert!(hub
                .clipboard_insert(&image(seed, big))
                .unwrap()
                .unwrap()
                .is_empty());
        }
        let removed = hub.clipboard_insert(&image(3, 1)).unwrap().unwrap();
        assert_eq!(removed, [image_file(&hash(1)), thumb_file(&hash(1))]);
        assert_eq!(list(&hub, Default::default()).total, 2);
    }

    #[test]
    fn clearing_and_expiring_leave_pins_until_everything_is_asked_for() {
        let mut hub = Hub::in_memory().unwrap();
        for seed in 1..=3 {
            hub.clipboard_insert(&image(seed, 5)).unwrap().unwrap();
        }
        let oldest = list(&hub, Default::default()).items.remove(2);
        hub.clipboard_pin(&oldest.id, true).unwrap();
        assert_eq!(hub.clipboard_expire(2_500).unwrap().len(), 2);
        assert_eq!(list(&hub, Default::default()).total, 2);
        assert_eq!(hub.clipboard_clear(false).unwrap().len(), 2);
        assert_eq!(list(&hub, Default::default()).items, {
            let mut kept = oldest.clone();
            kept.pinned = true;
            vec![kept]
        });
        assert_eq!(hub.clipboard_clear(true).unwrap().len(), 2);
        assert_eq!(list(&hub, Default::default()).total, 0);
        assert!(hub.clipboard_delete(&oldest.id).unwrap().is_empty());
    }

    #[test]
    fn a_list_shows_a_preview_and_one_entry_its_whole_text() {
        let mut hub = Hub::in_memory().unwrap();
        let body = format!("baris satu\nbaris dua {}", "é".repeat(1_000));
        hub.clipboard_insert(&text(1, &body, Default::default()))
            .unwrap()
            .unwrap();
        let item = list(&hub, Default::default()).items.remove(0);
        assert_eq!(item.preview.as_deref(), Some(&b"baris sa"[..]));
        assert_eq!(item.text, None);
        assert_eq!(item.chars, Some(body.chars().count() as i64));
        assert_eq!(item.lines, Some(2));
        assert_eq!(item.byte_size, body.len() as i64);
        let whole = hub.clipboard_get(&item.id).unwrap().unwrap();
        assert_eq!(whole.text, Some(body.into_bytes()));
        assert_eq!(hub.clipboard_get("missing").unwrap(), None);
    }

    #[test]
    fn oversized_empty_and_path_bearing_entries_are_refused() {
        let mut hub = Hub::in_memory().unwrap();
        let mut refused = |entry: ClipboardInsert| {
            assert_eq!(hub.clipboard_insert(&entry).unwrap(), None);
        };
        refused(text(1, "", Default::default()));
        refused(text(
            1,
            &"a".repeat(MAX_CLIPBOARD_TEXT_BYTES + 1),
            Default::default(),
        ));
        let mut wide = text(1, "a", Default::default());
        if let ClipboardContent::Text { preview, .. } = &mut wide.content {
            *preview = vec![0; MAX_CLIPBOARD_PREVIEW_BYTES + SEALING + 1];
        }
        refused(wide);
        refused(image(1, 0));
        let mut short = text(1, "a", Default::default());
        short.hash = "ab".into();
        refused(short);
        for (exe, host) in [
            (Some("C:\\Users\\me\\Code.exe"), None),
            (None, Some("github.com/me?token=1")),
            (None, Some("me@github.com")),
        ] {
            refused(text(
                1,
                "a",
                ClipboardSource {
                    kind: Some("windows".into()),
                    app_exe: exe.map(Into::into),
                    site_host: host.map(Into::into),
                    ..Default::default()
                },
            ));
        }
        assert_eq!(list(&hub, Default::default()).total, 0);
    }
}
