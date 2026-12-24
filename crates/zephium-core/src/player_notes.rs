//! What the player-marker scriptlet tried for a video, as one line of the log.
//!
//! The scriptlet runs in the page's own world, so what it tells may be the
//! page's: every field is one of a closed set or a small number, and a marker
//! is written only when the program in use names it. No address, title or id
//! of a video has a way in.

use serde::Deserialize;

/// Longer than any note the scriptlet writes.
pub const MAX_NOTE_BYTES: usize = 256;
/// How the scriptlet is called in a program, up to its list of markers.
const CALL: &str = "zephiumPlayerMarker(\"";

/// What a document told of, beside the links pressed in it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Told {
    pub player: String,
}

/// The markers a scriptlet program runs with.
pub fn markers_in(program: &str) -> Option<Vec<String>> {
    // From the quote on: the argument is a JSON string holding a JSON list.
    let at = program.find(CALL)? + CALL.len() - 1;
    let argument = serde_json::Deserializer::from_str(program.get(at..)?)
        .into_iter::<String>()
        .next()?
        .ok()?;
    serde_json::from_str(&argument).ok()
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Event {
    MarkerTry,
    MarkerOk,
    MarkerRejected,
    MarkerTimeout,
    FallbackMarkerless,
    CaptchaExcluded,
    GaveUp,
}

impl Event {
    const fn name(self) -> &'static str {
        match self {
            Self::MarkerTry => "marker_try",
            Self::MarkerOk => "marker_ok",
            Self::MarkerRejected => "marker_rejected",
            Self::MarkerTimeout => "marker_timeout",
            Self::FallbackMarkerless => "fallback_markerless",
            Self::CaptchaExcluded => "captcha_excluded",
            Self::GaveUp => "gave_up",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Status {
    Ok,
    Unplayable,
    LoginRequired,
    Error,
    Timeout,
}

impl Status {
    const fn name(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Unplayable => "UNPLAYABLE",
            Self::LoginRequired => "LOGIN_REQUIRED",
            Self::Error => "ERROR",
            Self::Timeout => "TIMEOUT",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    event: Event,
    marker: String,
    attempt: u8,
    of: u8,
    status: Status,
    elapsed_ms: u32,
}

/// The line for a note, or none for one the scriptlet would not write.
pub fn line(note: &str, known: &[String]) -> Option<String> {
    if note.len() > MAX_NOTE_BYTES {
        return None;
    }
    let note: Note = serde_json::from_str(note).ok()?;
    let marker = if note.marker == "none" {
        "none"
    } else {
        known.iter().find(|known| **known == note.marker)?
    };
    (note.attempt <= note.of && note.of <= 9).then(|| {
        format!(
            "player-marker: event={} marker={marker} attempt={}/{} status={} elapsed_ms={}",
            note.event.name(),
            note.attempt,
            note.of,
            note.status.name(),
            note.elapsed_ms,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &str = "dQw4w9WgXcQ";

    fn known() -> Vec<String> {
        ["channel", "oaeb", "eafg"].map(str::to_owned).to_vec()
    }

    fn note(event: &str, marker: &str, status: &str) -> String {
        format!(
            r#"{{"event":"{event}","marker":"{marker}","attempt":2,"of":4,"status":"{status}","elapsed_ms":1234}}"#
        )
    }

    #[test]
    fn a_note_becomes_one_line_of_names_and_numbers() {
        assert_eq!(
            line(&note("marker_try", "oaeb", "UNPLAYABLE"), &known()).as_deref(),
            Some("player-marker: event=marker_try marker=oaeb attempt=2/4 status=UNPLAYABLE elapsed_ms=1234")
        );
        for event in [
            "marker_try",
            "marker_ok",
            "marker_rejected",
            "marker_timeout",
            "fallback_markerless",
            "captcha_excluded",
            "gave_up",
        ] {
            for status in ["OK", "UNPLAYABLE", "LOGIN_REQUIRED", "ERROR", "TIMEOUT"] {
                let line = line(&note(event, "none", status), &known()).unwrap();
                assert!(line.contains(&format!("event={event} marker=none")));
                assert!(line.contains(&format!("status={status} ")));
            }
        }
    }

    #[test]
    fn nothing_of_a_page_or_video_gets_into_the_log() {
        let address = format!("https://www.youtube.com/watch?v={VIDEO}");
        for forged in [
            note("marker_try", VIDEO, "OK"),
            note("marker_try", &address, "OK"),
            note(VIDEO, "oaeb", "OK"),
            note("marker_try", "oaeb", VIDEO),
            note("marker_try", "oaeb\\nstartup: forged", "OK"),
            note("marker_try", "oaeb", "OK").replace('}', &format!(r#","id":"{VIDEO}"}}"#)),
            note("marker_try", "oaeb", "OK").replace("1234", &format!("\"{VIDEO}\"")),
            note("marker_try", "oaeb", "OK").replace("\"of\":4", "\"of\":1"),
            note("marker_try", "oaeb", "OK").replace("\"attempt\":2", "\"attempt\":-1"),
            format!("{}{}", note("marker_try", "oaeb", "OK"), " ".repeat(300)),
            address,
            String::new(),
        ] {
            assert_eq!(line(&forged, &known()), None, "{forged}");
        }
        // Nor a marker the program in use does not have.
        assert_eq!(line(&note("marker_try", "yahi", "OK"), &known()), None);
        assert_eq!(line(&note("marker_try", "oaeb", "OK"), &[]), None);
    }

    #[test]
    fn markers_are_read_from_the_program_s_own_call() {
        let call = r#"function zephiumPlayerMarker(markers, hold) {}
try { zephiumPlayerMarker("[\"channel\",\"oaeb\",\"eafg\"]", "a=b") } catch ( e ) { }"#;
        assert_eq!(markers_in(call), Some(known()));
        for none in [
            "",
            "function zephiumPlayerMarker(markers) {}",
            r#"zephiumPlayerMarker("channel")"#,
            r#"zephiumPlayerMarker("[\"channel"#,
        ] {
            assert_eq!(markers_in(none), None, "{none}");
        }
    }
}
