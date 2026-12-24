//! Songs looked up by name: a page names a song only as text (artist and
//! title), and the managed yt-dlp finds and saves its audio from a public
//! YouTube search. Nothing of the page's own audio, address or sign-in is
//! used: a lookup never carries cookies, headers or a page URL.
//!
//! The text comes from a web page. [`AudioTrack`] is the only way into a
//! search and can only be built cleaned, so [`crate::policy::validate_url`]
//! stays the gate for every address and never learns about searches.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use prism_video::{
    AudioFormat, Choice, ChoiceKind, OutputOptions, RequestContext, VideoInfo, VideoService,
    YtDlpJob,
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::policy::{safe_file_name, validate_url};
use crate::settings::VideoPreset;

/// Most songs one press may queue.
pub const MAX_LOOKUP_TRACKS: usize = 50;
/// Longest artist or title kept, in characters.
pub const MAX_TRACK_FIELD_CHARS: usize = 120;

/// Longest path most Windows programs open, yt-dlp and ffmpeg among them, in
/// UTF-16 units.
const MAX_PATH_UNITS: usize = 259;
/// Kept free after a file's name for its number (` (999)`) and what yt-dlp
/// adds while it works (`.f251.webm.part-Frag9999.part`).
const WORK_SUFFIX_UNITS: usize = 40;
/// Longest file name, and the shortest a long folder may leave a song.
const MAX_FILE_UNITS: usize = 200;
const MIN_FILE_UNITS: usize = 60;
/// Longest folder made for an album or a playlist, and the shortest one
/// still worth making.
const MAX_FOLDER_UNITS: usize = 80;
const MIN_FOLDER_UNITS: usize = 20;

/// Length as Windows counts it.
fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text` in at most `room` units, cut between characters. A cut leaves no
/// space or dot at the end, which Windows would drop.
fn cut(text: &str, room: usize) -> &str {
    let mut used = 0;
    for (at, c) in text.char_indices() {
        used += c.len_utf16();
        if used > room {
            return text[..at].trim_end_matches(['.', ' ']);
        }
    }
    text
}

/// How long a song's file name may be in `dir`.
pub(crate) fn file_room(dir: &Path) -> usize {
    let taken = units(&dir.to_string_lossy()) + 1 + WORK_SUFFIX_UNITS;
    MAX_PATH_UNITS
        .saturating_sub(taken)
        .clamp(MIN_FILE_UNITS, MAX_FILE_UNITS)
}

/// Characters that show nothing or reorder text around them.
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}'
    )
}

/// One field of page text made plain: no control or invisible characters,
/// single spaces, no leading dashes (nothing that reads as an option), at
/// most [`MAX_TRACK_FIELD_CHARS`]. `None` when nothing is left.
fn clean_field(raw: &str) -> Option<String> {
    let plain: String = raw
        .chars()
        .take(MAX_TRACK_FIELD_CHARS * 8)
        .filter(|c| !invisible(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let spaced = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = spaced
        .trim_start_matches(['-', ' '])
        .chars()
        .take(MAX_TRACK_FIELD_CHARS)
        .collect();
    let cut = cut.trim_end();
    (!cut.is_empty()).then(|| cut.to_string())
}

/// A song to look up: its cleaned artist and title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrack {
    artist: String,
    title: String,
}

impl AudioTrack {
    /// `None` when either is empty once cleaned.
    pub fn new(artist: &str, title: &str) -> Option<Self> {
        Some(Self {
            artist: clean_field(artist)?,
            title: clean_field(title)?,
        })
    }

    /// The song a stored job was for, from its [`Self::label`].
    pub(crate) fn from_label(label: &str) -> Option<Self> {
        let (artist, title) = label.split_once(" - ")?;
        Self::new(artist, title)
    }

    pub fn artist(&self) -> &str {
        &self.artist
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// `Artist - Title`, as the queue shows it.
    pub fn label(&self) -> String {
        format!("{} - {}", self.artist, self.title)
    }

    /// The search yt-dlp runs: its first public YouTube result.
    pub fn query(&self) -> String {
        format!("ytsearch1:{} audio", self.label())
    }

    /// The same search as a web address, for the job's record.
    pub(crate) fn search_url(&self) -> Option<Url> {
        Url::parse_with_params(
            "https://www.youtube.com/results",
            [("search_query", format!("{} audio", self.label()))],
        )
        .ok()
    }

    /// `Artist - Title.mp3`, safe in a download folder and at most `room`
    /// long ([`file_room`]).
    pub(crate) fn file_name(&self, preset: VideoPreset, room: usize) -> String {
        let ext = audio_format(preset).ext();
        // A title is text, not a path: its slashes would drop all before them.
        let label = self.label().replace(['/', '\\'], "_");
        let stem = cut(&label, room.saturating_sub(ext.len() + 1));
        safe_file_name(&format!("{stem}.{ext}"))
    }
}

/// What a page listed songs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum CollectionType {
    Album,
    Playlist,
}

/// The album or playlist songs were listed in, as the page's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCollection {
    pub name: String,
    /// The album's artist.
    pub artist: Option<String>,
    pub kind: CollectionType,
}

impl AudioCollection {
    /// `Artist - Album`, or the playlist's name: one folder's name, never a
    /// path, at most [`MAX_FOLDER_UNITS`] long. `None` when nothing is left
    /// of it.
    pub fn folder_name(&self) -> Option<String> {
        let name = clean_field(&self.name)?;
        let artist = self.artist.as_deref().and_then(clean_field);
        let label = match (self.kind, artist) {
            (CollectionType::Album, Some(artist)) => format!("{artist} - {name}"),
            _ => name,
        };
        // Text, not a path: a name keeps what stands around its slashes.
        let flat = label.replace(['/', '\\'], "-");
        if flat.trim_matches(['.', ' ']).is_empty() {
            return None;
        }
        Some(cut(&safe_file_name(&flat), MAX_FOLDER_UNITS).to_string())
    }
}

/// Songs to look up with one press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioBatch {
    pub preset: VideoPreset,
    pub tracks: Vec<AudioTrack>,
    /// What they were listed in; `None` for the song now playing.
    pub collection: Option<AudioCollection>,
}

impl AudioBatch {
    /// Where the songs go: several songs of a list into its own folder in
    /// `base`, anything else into `base` itself. Reads the disk.
    pub(crate) fn dir(&self, base: &Path) -> PathBuf {
        let room = MAX_PATH_UNITS
            .saturating_sub(WORK_SUFFIX_UNITS + MIN_FILE_UNITS + 2)
            .saturating_sub(units(&base.to_string_lossy()));
        let name = self
            .collection
            .as_ref()
            .filter(|_| self.tracks.len() > 1 && room >= MIN_FOLDER_UNITS)
            .and_then(AudioCollection::folder_name);
        let Some(name) = name else {
            return base.to_path_buf();
        };
        let name = cut(&name, room);
        // An earlier download's folder is used again; a file is not one.
        std::iter::once(base.join(name))
            .chain((1..100).map(|n| base.join(format!("{name} ({n})"))))
            .find(|dir| dir.is_dir() || !dir.exists())
            .unwrap_or_else(|| base.to_path_buf())
    }
}

/// The songs a page named, cleaned, each once, in order, at most
/// [`MAX_LOOKUP_TRACKS`].
pub fn lookup_tracks<'a>(named: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<AudioTrack> {
    let mut seen = HashSet::new();
    named
        .into_iter()
        .filter_map(|(artist, title)| AudioTrack::new(artist, title))
        .filter(|track| seen.insert(track.label().to_lowercase()))
        .take(MAX_LOOKUP_TRACKS)
        .collect()
}

/// A song in the queue.
#[derive(Debug, Clone)]
pub(crate) struct AudioStart {
    pub track: AudioTrack,
    pub dir: PathBuf,
    pub preset: VideoPreset,
    /// The file this job alone writes in `dir`.
    pub file_name: String,
}

fn audio_format(preset: VideoPreset) -> AudioFormat {
    match preset {
        VideoPreset::M4a => AudioFormat::M4a,
        _ => AudioFormat::Mp3,
    }
}

/// `file_name` without its extension, as the job's files are named.
pub(crate) fn stem(file_name: &str) -> &str {
    file_name.rsplit_once('.').map_or(file_name, |(s, _)| s)
}

/// `stem` as a literal yt-dlp output template. yt-dlp reads `%` as a field
/// and expands `$NAME` and a leading `~` like a shell; each of those is
/// written so that it stands for itself.
fn literal_template(stem: &str) -> String {
    let mut out = String::with_capacity(stem.len() + 16);
    for (at, c) in stem.char_indices() {
        match c {
            '%' => out.push_str("%%"),
            '$' => out.push_str("%(zephium_text|$)s"),
            '~' if at == 0 => out.push_str("%(zephium_text|~)s"),
            c => out.push(c),
        }
    }
    out.push_str(".%(ext)s");
    out
}

/// The search for a song: it saves nothing and prints the first video's id
/// on the line prism-video reads a job's result from, for [`found_video`].
/// No cookies, no page headers; prism-video ends every command with `--`
/// and the job's target, here the search.
pub(crate) fn search_job(track: &AudioTrack, ipv4: bool) -> YtDlpJob {
    let mut args = vec![
        "--simulate",
        "--flat-playlist",
        "--no-playlist",
        "--color",
        "never",
        "--print",
        "PRISMFILE %(id)j",
    ];
    if ipv4 {
        args.push("--force-ipv4");
    }
    YtDlpJob {
        url: track.query(),
        args: args.into_iter().map(str::to_string).collect(),
        output_dir: PathBuf::new(),
        context: RequestContext::default(),
        reason: "search".into(),
        section: None,
    }
}

/// The address of the video a [`search_job`] named; `None` for anything but
/// a plain YouTube video id.
pub(crate) fn found_video(named: &Path) -> Option<Url> {
    let id = named.to_str()?;
    let plain = (6..=20).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !plain {
        return None;
    }
    validate_url(&format!("https://www.youtube.com/watch?v={id}")).ok()
}

/// The download of the video found for a song: audio only, no playlist, no
/// cookies, no page headers.
pub(crate) fn audio_job(service: &VideoService, start: &AudioStart, video: &Url) -> YtDlpJob {
    let format = audio_format(start.preset);
    let choice = Choice {
        id: "audio".into(),
        kind: ChoiceKind::Audio,
        // YouTube's own AAC needs no second encoding.
        audio_format_id: (format == AudioFormat::M4a).then(|| "ba[ext=m4a]".to_string()),
        audio_format: Some(format),
        audio_bitrate_kbps: match start.preset {
            VideoPreset::Mp3_192k => Some(192),
            VideoPreset::M4a => None,
            _ => Some(320),
        },
        ..Choice::default()
    };
    let output = OutputOptions {
        audio_format: format,
        output_dir: start.dir.clone(),
        file_template: literal_template(stem(&start.file_name)),
        embed_thumbnail: false,
        write_thumbnail: false,
        embed_chapters: false,
        ..OutputOptions::default()
    };
    let info = VideoInfo {
        webpage_url: video.to_string(),
        ..VideoInfo::default()
    };
    service.plan_ytdlp_forced(&info, &choice, &output, &RequestContext::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(artist: &str, title: &str, preset: VideoPreset) -> AudioStart {
        let track = AudioTrack::new(artist, title).unwrap();
        AudioStart {
            file_name: track.file_name(preset, MAX_FILE_UNITS),
            track,
            dir: PathBuf::from("C:/Music"),
            preset,
        }
    }

    /// The search's command and the download's.
    fn commands(start: &AudioStart) -> [Vec<String>; 2] {
        let service = VideoService::new(
            PathBuf::from("C:/no-tools"),
            crate::media::video_options(
                Some("http://127.0.0.1:8080".into()),
                &crate::settings::PrismSettings::default(),
            ),
        );
        let video = found_video(Path::new("tGv7CUutzqU")).unwrap();
        [
            service.ytdlp_command_line(&search_job(&start.track, false), None),
            service.ytdlp_command_line(&audio_job(&service, start, &video), None),
        ]
    }

    #[test]
    fn page_text_is_cleaned_before_it_can_name_a_song() {
        let track = AudioTrack::new("  The\n1975\u{0} ", "About\tYou\u{202E}\u{200B}").unwrap();
        assert_eq!(track.label(), "The 1975 - About You");
        assert_eq!(track.query(), "ytsearch1:The 1975 - About You audio");
        for (artist, title) in [
            ("", "x"),
            ("x", " \n\t "),
            ("x", "\u{0}\u{1}"),
            ("---", "x"),
            ("x", "- -- -"),
            ("\u{200B}", "x"),
        ] {
            assert_eq!(AudioTrack::new(artist, title), None, "{artist:?} {title:?}");
        }
    }

    #[test]
    fn page_text_never_reads_as_an_option() {
        for (raw, left) in [
            ("--exec calc.exe", "exec calc.exe"),
            ("-o C:/evil", "o C:/evil"),
            ("\n-- --config x", "config x"),
            ("\u{200B}--exec", "exec"),
        ] {
            let track = AudioTrack::new(raw, raw).unwrap();
            assert_eq!(track.artist(), left);
            assert_eq!(track.title(), left);
        }
        let long = AudioTrack::new(&"é".repeat(5_000), "x").unwrap();
        assert_eq!(long.artist().chars().count(), MAX_TRACK_FIELD_CHARS);
    }

    #[test]
    fn the_search_is_the_one_argument_after_the_separator() {
        let [search, args] = commands(&start("--exec calc", "-o x --", VideoPreset::Mp3_320k));
        for (args, target) in [
            (&search, "ytsearch1:exec calc - o x -- audio"),
            (&args, "https://www.youtube.com/watch?v=tGv7CUutzqU"),
        ] {
            let separator = args.iter().position(|a| a == "--").unwrap();
            assert_eq!(separator, args.len() - 2, "{args:?}");
            assert_eq!(args[separator + 1], target);
            for flag in ["--ignore-config", "--encoding", "--no-playlist", "--proxy"] {
                assert!(args[..separator].iter().any(|a| a == flag), "{flag}");
            }
        }
        assert!(search.contains(&"--simulate".to_string()));
        assert!(args.contains(&"-x".to_string()));
        let after = |flag: &str| {
            let at = args.iter().position(|a| a == flag).unwrap();
            args[at + 1].as_str()
        };
        assert_eq!(after("--audio-format"), "mp3");
        assert_eq!(after("--audio-quality"), "320K");
        assert_eq!(after("--proxy"), "http://127.0.0.1:8080");
        assert_eq!(after("-P"), "C:/Music");
    }

    #[test]
    fn a_lookup_carries_no_cookies_headers_or_page_address() {
        for preset in [
            VideoPreset::Mp3_320k,
            VideoPreset::Mp3_192k,
            VideoPreset::M4a,
        ] {
            let args = commands(&start("A", "B", preset)).concat();
            assert!(!args.iter().any(|a| {
                a.contains("cookie")
                    || a.contains("--add-headers")
                    || a.contains("spotify")
                    || a.contains("--impersonate")
            }));
        }
        let [_, args] = commands(&start("A", "B", VideoPreset::M4a));
        assert!(args.contains(&"ba[ext=m4a]/ba/b".to_string()));
        let [_, args] = commands(&start("A", "B", VideoPreset::Mp3_192k));
        assert!(args.contains(&"192K".to_string()));
    }

    #[test]
    fn only_a_video_id_becomes_the_download() {
        assert_eq!(
            found_video(Path::new("tGv7CUutzqU")).unwrap().as_str(),
            "https://www.youtube.com/watch?v=tGv7CUutzqU"
        );
        for bad in [
            "",
            "short",
            "../../../x",
            "https://e.com",
            "a&list=PL12",
            "--exec x",
        ] {
            assert_eq!(found_video(Path::new(bad)), None, "{bad}");
        }
    }

    #[test]
    fn a_search_is_never_an_address() {
        let track = AudioTrack::new("A", "B").unwrap();
        assert!(crate::policy::validate_url(&track.query()).is_err());
        assert!(crate::policy::validate_url("ytsearch1:https://e.com").is_err());
        let shown = track.search_url().unwrap();
        assert!(crate::policy::validate_url(shown.as_str()).is_ok());
    }

    #[test]
    fn files_are_named_after_the_song_and_stay_in_the_folder() {
        let name = |a, t| {
            AudioTrack::new(a, t)
                .unwrap()
                .file_name(VideoPreset::Mp3_320k, MAX_FILE_UNITS)
        };
        assert_eq!(name("The 1975", "About You"), "The 1975 - About You.mp3");
        assert_eq!(name("AC/DC", "T.N.T."), "AC_DC - T.N.T..mp3");
        assert_eq!(name("..\\..\\x", "a:b?"), ".._.._x - a_b_.mp3");
        assert!(name(&"漢".repeat(120), &"字".repeat(120)).ends_with(".mp3"));
        assert_eq!(
            literal_template("100% A$AP ~x"),
            "100%% A%(zephium_text|$)sAP ~x.%(ext)s"
        );
        assert_eq!(literal_template("~x"), "%(zephium_text|~)sx.%(ext)s");
    }

    fn listed(kind: CollectionType, artist: Option<&str>, name: &str) -> AudioCollection {
        AudioCollection {
            name: name.into(),
            artist: artist.map(str::to_string),
            kind,
        }
    }

    #[test]
    fn an_album_folder_names_its_artist_and_a_playlist_folder_only_itself() {
        use CollectionType::{Album, Playlist};
        let folder = |kind, artist, name| listed(kind, artist, name).folder_name();
        for (kind, artist, name, want) in [
            (Album, Some("The 1975"), "Notes", "The 1975 - Notes"),
            (Album, None, "Notes", "Notes"),
            (Album, Some(" \u{200B}"), "Notes", "Notes"),
            (Playlist, Some("Curator"), "Road trip", "Road trip"),
            (
                Album,
                Some("AC/DC"),
                "Back\\In: Black?",
                "AC-DC - Back-In_ Black_",
            ),
            (
                Playlist,
                None,
                "2010/2020 <hits> | \"best\"*",
                "2010-2020 _hits_ _ _best__",
            ),
            (Playlist, None, "CON", "_CON"),
            (Playlist, None, "nul.txt", "_nul.txt"),
            (Playlist, None, "../../Windows", "..-..-Windows"),
            (Playlist, None, "C:\\Windows", "C_-Windows"),
            (Playlist, None, "Chill... ", "Chill"),
        ] {
            assert_eq!(
                folder(kind, artist, name).as_deref(),
                Some(want),
                "{name:?}"
            );
        }
        for name in ["", " ", "..", ". .", "\u{0}\u{202E}", "---"] {
            assert_eq!(folder(Playlist, None, name), None, "{name:?}");
        }
    }

    #[test]
    fn a_long_folder_name_is_cut_between_characters() {
        for (raw, left) in [("x", 80), ("é", 80), ("漢", 66), ("🎧", 40)] {
            let name = listed(CollectionType::Playlist, None, &raw.repeat(300))
                .folder_name()
                .unwrap();
            assert_eq!(name, raw.repeat(left));
        }
        // A cut that ends on a space or a dot leaves neither.
        let spaced = format!("{} . tail", "x".repeat(78));
        let name = listed(CollectionType::Playlist, None, &spaced).folder_name();
        assert_eq!(name, Some("x".repeat(78)));
    }

    #[test]
    fn only_several_songs_of_a_list_get_a_folder_of_their_own() {
        let base = tempfile::tempdir().unwrap();
        let batch = |count: usize, collection| AudioBatch {
            preset: VideoPreset::M4a,
            tracks: lookup_tracks([("A", "1"), ("A", "2")].into_iter().take(count)),
            collection,
        };
        let album = || Some(listed(CollectionType::Album, Some("A"), "B"));
        assert_eq!(
            batch(2, album()).dir(base.path()),
            base.path().join("A - B")
        );
        assert_eq!(batch(1, album()).dir(base.path()), base.path());
        assert_eq!(batch(2, None).dir(base.path()), base.path());
        let unnamed = Some(listed(CollectionType::Playlist, None, ".."));
        assert_eq!(batch(2, unnamed).dir(base.path()), base.path());
        // The folder is shared with an earlier download of the same album, but
        // a file that has its name is left alone.
        std::fs::create_dir(base.path().join("A - B")).unwrap();
        assert_eq!(
            batch(2, album()).dir(base.path()),
            base.path().join("A - B")
        );
        std::fs::write(base.path().join("C"), b"mine").unwrap();
        let taken = Some(listed(CollectionType::Playlist, None, "C"));
        assert_eq!(batch(2, taken).dir(base.path()), base.path().join("C (1)"));
    }

    #[test]
    fn a_song_in_its_folder_fits_a_windows_path() {
        let long = "x".repeat(300);
        let batch = AudioBatch {
            preset: VideoPreset::Mp3_320k,
            tracks: lookup_tracks([(long.as_str(), long.as_str()), ("A", "2")]),
            collection: Some(listed(CollectionType::Album, Some(&long), &long)),
        };
        for base in [20, 60, 100, 120] {
            let base = PathBuf::from(format!("C:\\{}", "b".repeat(base)));
            let dir = batch.dir(&base);
            assert_ne!(dir, base);
            let name = batch.tracks[0].file_name(batch.preset, file_room(&dir));
            assert!(name.ends_with(".mp3"));
            let path = units(&dir.to_string_lossy()) + 1 + units(&name) + WORK_SUFFIX_UNITS;
            assert!(path <= MAX_PATH_UNITS, "{path}");
        }
        // Too deep for a folder of its own: the songs stay in the base.
        let deep = PathBuf::from(format!("C:\\{}", "b".repeat(180)));
        assert_eq!(batch.dir(&deep), deep);
    }

    #[test]
    fn a_page_queues_each_song_once_in_order_up_to_the_cap() {
        let named: Vec<(String, String)> = (0..80)
            .map(|i| ("Artist".to_string(), format!("Song {}", i / 2)))
            .collect();
        let pairs = || named.iter().map(|(a, t)| (a.as_str(), t.as_str()));
        let tracks = lookup_tracks(pairs().chain([("artist", "SONG 0"), ("", "x")]));
        assert_eq!(tracks.len(), 40);
        assert_eq!(tracks[0].title(), "Song 0");
        assert_eq!(tracks[39].title(), "Song 39");
        let many: Vec<String> = (0..200).map(|i| format!("Song {i}")).collect();
        let tracks = lookup_tracks(many.iter().map(|t| ("Artist", t.as_str())));
        assert_eq!(tracks.len(), MAX_LOOKUP_TRACKS);
        assert_eq!(tracks[49].title(), "Song 49");
    }

    #[test]
    fn a_stored_label_names_the_same_search() {
        for (artist, title) in [("A", "B"), ("A - C", "B - D"), ("The 1975", "I - II")] {
            let track = AudioTrack::new(artist, title).unwrap();
            let again = AudioTrack::from_label(&track.label()).unwrap();
            assert_eq!(again.query(), track.query());
        }
    }
}
