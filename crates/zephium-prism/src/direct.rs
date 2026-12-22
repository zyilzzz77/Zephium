//! The fast way for a media download: a stream that is one whole file on the
//! web goes through the segmented engine, with the Space's connections, limit
//! and proxy, and ffmpeg then writes the same tags yt-dlp would.
//!
//! It only ever adds speed. Whatever does not fit (separate picture and
//! sound, HLS or DASH, audio to convert, subtitles, a stream that wants the
//! Space's cookies) and whatever fails (a 403, a web page instead of the
//! video) is left to yt-dlp, with nothing of the attempt left behind.

use std::path::{Path, PathBuf};
use std::time::Duration;

use prism_engine::{remove_part_file, DownloadRequest, Engine, ProgressSnapshot, ResumeState};
use prism_video::{CancellationToken, Plan, PostProcess, RequestContext, StreamRole, StreamSpec};
use url::Url;

use crate::policy::{safe_file_name, validate_url};
use crate::proxy::PrismProxy;
use crate::settings::PrismSettings;

/// How often the row hears how far a download is.
const TICK: Duration = Duration::from_millis(250);

/// How a direct download ended.
#[derive(Debug)]
pub(crate) enum Fetched {
    Saved(PathBuf),
    /// Stopped by the user, with what a later run can go on from.
    Stopped(Option<Box<ResumeState>>),
    /// Not to be had this way.
    Refused,
}

/// The single file a plan downloads.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DirectStream {
    url: Url,
    spec: StreamSpec,
    pub(crate) post: PostProcess,
}

impl DirectStream {
    /// The only file `plan` needs, when the engine may fetch it as it is;
    /// `page` is where the video was found. Looks whether its result is
    /// already on the disk.
    pub(crate) fn of(plan: Plan, page: &Url, ctx: &RequestContext) -> Option<Self> {
        let Plan::Accelerated(mut plan) = plan else {
            return None;
        };
        let spec = plan.streams.pop().filter(|_| plan.streams.is_empty())?;
        let post = plan.post;
        let url = validate_url(&spec.url).ok()?;
        // Not from an encrypted page down to a plain stream.
        let safe = url.scheme() == "https" || page.scheme() == "http";
        // A stream that asks for the Space's sign-in is yt-dlp's, which
        // keeps each cookie to its own site.
        let signed_in = ctx.cookies.is_some() && spec.headers.iter().any(|(k, _)| is(k, "cookie"));
        let as_it_is = spec.role == StreamRole::Muxed
            && spec.ext.eq_ignore_ascii_case(post.container.ext())
            && post.audio_conversion.is_none()
            && post.cut.is_none()
            && post.sponsorblock.is_none();
        (safe && !signed_in && as_it_is && !post.output_path.exists()).then_some(Self {
            url,
            spec,
            post,
        })
    }

    /// The engine's request for the file, saved in `dir` until ffmpeg has
    /// finished it.
    pub(crate) fn request(
        &self,
        dir: &Path,
        settings: &PrismSettings,
        proxy: &PrismProxy,
    ) -> DownloadRequest {
        let mut request = DownloadRequest::new(self.url.clone(), dir);
        request.destination.file_name = Some(safe_file_name(&self.spec.file_name));
        for (name, value) in &self.spec.headers {
            let value = value.clone();
            if is(name, "cookie") {
                request.cookies = Some(value);
            } else if is(name, "referer") {
                request.referer = Some(value);
            } else if is(name, "user-agent") {
                request.user_agent = Some(value);
            } else {
                request.headers.push((name.clone(), value));
            }
        }
        request.proxy = Some(proxy.engine_config_for(&self.url));
        request.connections = settings.media_connections();
        request.speed_limit = settings.speed_limit_bytes();
        request.max_request_size = self.spec.chunk_size;
        // A sign-in page is not the video.
        request.expect_file = true;
        // yt-dlp is the better second try.
        request.max_retries = Some(2);
        request
    }

    /// Downloads the file, telling `report` how far it is, until it is done
    /// or `token` stops it.
    pub(crate) async fn fetch(
        &self,
        engine: &Engine,
        request: DownloadRequest,
        resume: Option<ResumeState>,
        token: &CancellationToken,
        report: impl Fn(&ProgressSnapshot),
    ) -> Fetched {
        let handle = engine.start(request, resume, Vec::new());
        let mut tick = tokio::time::interval(TICK);
        while !handle.is_finished() {
            tokio::select! {
                biased;
                () = token.cancelled() => {
                    let state = handle.pause().await;
                    // It may have finished just before.
                    if let Ok(done) = handle.wait().await {
                        remove_part_file(&done.path);
                        return Fetched::Stopped(None);
                    }
                    return Fetched::Stopped(state.map(Box::new));
                }
                _ = tick.tick() => report(&handle.snapshot()),
            }
        }
        let part = handle.part_path();
        match handle.wait().await {
            Ok(done) if !self.spec.size_exact || self.spec.size == Some(done.size) => {
                return Fetched::Saved(done.path);
            }
            Ok(done) => remove_part_file(&done.path),
            Err(_) => {
                if let Some(part) = part {
                    remove_part_file(&part);
                }
            }
        }
        Fetched::Refused
    }

    /// What a paused download stores: how far it is, under the address of
    /// its `page`. The stream's own is signed, and is found anew.
    pub(crate) fn checkpoint(&self, mut state: ResumeState, page: &Url) -> Option<String> {
        state.url = page.clone();
        state.final_url = None;
        serde_json::to_string(&state).ok()
    }

    /// A stored [`Self::checkpoint`] of this very file in `dir`, for the
    /// address it has now.
    pub(crate) fn resume(&self, dir: &Path, checkpoint: &str) -> Option<ResumeState> {
        let mut state: ResumeState = serde_json::from_str(checkpoint).ok()?;
        let name = safe_file_name(&self.spec.file_name);
        let same = state
            .final_path
            .file_stem()
            .zip(Path::new(&name).file_stem())
            .is_some_and(|(had, has)| {
                had.to_string_lossy()
                    .starts_with(has.to_string_lossy().as_ref())
            });
        let here = [&state.part_path, &state.final_path]
            .iter()
            .all(|path| path.parent() == Some(dir));
        if !same || !here {
            return None;
        }
        state.url = self.url.clone();
        state.final_url = None;
        Some(state)
    }
}

fn is(name: &str, header: &str) -> bool {
    name.trim().eq_ignore_ascii_case(header)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use prism_engine::{EngineConfig, ProxyConfig};
    use prism_video::{
        Choice, ChoiceKind, Format, FormatKind, OutputOptions, SubtitleFormat, SubtitleTrack,
        VideoInfo, VideoOptions, VideoService,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::proxy::PrismProxyMode;

    pub(crate) const PAGE: &str = "https://www.example.com/watch/1";

    #[derive(Clone, Copy, PartialEq)]
    pub(crate) enum Answer {
        File,
        Forbidden,
        WebPage,
        /// Serves the first piece, then refuses the rest.
        Expires,
    }

    pub(crate) fn body(size: usize) -> Arc<Vec<u8>> {
        Arc::new((0..size).map(|i| (i * 31 % 251) as u8).collect())
    }

    /// A video server at `http://127.0.0.1`; answers with its address and the
    /// bytes it sent.
    pub(crate) async fn serve(data: Arc<Vec<u8>>, answer: Answer) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/v.mp4?sig=s3cret", listener.local_addr().unwrap());
        let sent = Arc::new(AtomicUsize::new(0));
        let counted = sent.clone();
        tokio::spawn(async move {
            let asked = Arc::new(AtomicUsize::new(0));
            while let Ok((mut sock, _)) = listener.accept().await {
                let (data, sent, asked) = (data.clone(), counted.clone(), asked.clone());
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match sock.read(&mut buf).await {
                            Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
                            _ => return,
                        }
                    }
                    let nth = asked.fetch_add(1, Ordering::SeqCst);
                    let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
                    if answer == Answer::Forbidden || (answer == Answer::Expires && nth > 0) {
                        let no = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = sock.write_all(no.as_bytes()).await;
                        return;
                    }
                    if answer == Answer::WebPage {
                        let page = "<!doctype html><html><body>Sign in</body></html>";
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            page.len()
                        );
                        let _ = sock.write_all((head + page).as_bytes()).await;
                        return;
                    }
                    let total = data.len();
                    let range = text
                        .lines()
                        .find_map(|l| l.strip_prefix("range: bytes="))
                        .and_then(|r| r.trim().split_once('-'))
                        .map(|(a, b)| {
                            let a: usize = a.parse().unwrap_or(0);
                            (a, b.parse().map_or(total - 1, |b: usize| b.min(total - 1)))
                        });
                    let (from, to) = range.unwrap_or((0, total - 1));
                    let mut head = format!(
                        "HTTP/1.1 {}\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nConnection: close\r\n",
                        if range.is_some() { "206 Partial Content" } else { "200 OK" },
                        to + 1 - from
                    );
                    if range.is_some() {
                        head += &format!("Content-Range: bytes {from}-{to}/{total}\r\n");
                    }
                    if sock.write_all((head + "\r\n").as_bytes()).await.is_err() {
                        return;
                    }
                    for chunk in data[from..=to].chunks(32 * 1024) {
                        if sock.write_all(chunk).await.is_err() {
                            return;
                        }
                        sent.fetch_add(chunk.len(), Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(3)).await;
                    }
                });
            }
        });
        (address, sent)
    }

    fn muxed(url: &str) -> Format {
        Format {
            format_id: "hd".into(),
            ext: "mp4".into(),
            kind: FormatKind::Muxed,
            vcodec: Some("avc1".into()),
            acodec: Some("mp4a.40.2".into()),
            protocol: "https".into(),
            url: Some(url.into()),
            usable: true,
            ..Format::default()
        }
    }

    pub(crate) fn info(page: &str, stream: &str) -> VideoInfo {
        VideoInfo {
            id: "1".into(),
            title: "Clip".into(),
            webpage_url: page.into(),
            formats: vec![muxed(stream)],
            ..VideoInfo::default()
        }
    }

    pub(crate) fn whole() -> Choice {
        Choice {
            id: "v".into(),
            kind: ChoiceKind::Video,
            format_id: Some("hd".into()),
            ..Choice::default()
        }
    }

    fn output(dir: &Path) -> OutputOptions {
        OutputOptions {
            output_dir: dir.to_path_buf(),
            embed_thumbnail: false,
            ..OutputOptions::default()
        }
    }

    fn planned(
        info: &VideoInfo,
        choice: &Choice,
        output: &OutputOptions,
        ctx: &RequestContext,
    ) -> Option<DirectStream> {
        let service = VideoService::new(PathBuf::from("."), VideoOptions::default());
        let page = Url::parse(&info.webpage_url).unwrap();
        DirectStream::of(service.plan(info, choice, output, ctx), &page, ctx)
    }

    fn stream(url: &str, dir: &Path) -> DirectStream {
        let ctx = RequestContext::default();
        planned(
            &info("http://127.0.0.1/watch", url),
            &whole(),
            &output(dir),
            &ctx,
        )
        .expect("one whole file")
    }

    fn engine() -> Engine {
        Engine::new(EngineConfig {
            temp_suffix: ".zephiumpart".into(),
            ..EngineConfig::default()
        })
    }

    pub(crate) fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn only_one_whole_file_on_the_web_is_taken_directly() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = "https://cdn.example.net/v.mp4";
        let none = RequestContext::default();
        let takes = |info: &VideoInfo, choice: &Choice, output: &OutputOptions| {
            planned(info, choice, output, &none).is_some()
        };
        let good = info(PAGE, cdn);
        let plain = output(dir.path());
        assert!(takes(&good, &whole(), &plain));

        // Other protocols, containers and addresses.
        type Edit = fn(&mut Format);
        let edits: [(&str, Edit); 8] = [
            ("hls", |f| f.protocol = "m3u8_native".into()),
            ("dash", |f| f.protocol = "http_dash_segments".into()),
            ("fragments", |f| f.fragmented = true),
            ("drm", |f| f.has_drm = true),
            ("webm", |f| f.ext = "webm".into()),
            ("plain http", |f| {
                f.url = Some("http://cdn.example.net/v".into())
            }),
            ("sign-in in it", |f| {
                f.url = Some("https://a:b@cdn.example.net/v".into())
            }),
            ("no address", |f| f.url = Some("https:///".into())),
        ];
        for (what, edit) in edits {
            let mut info = good.clone();
            edit(&mut info.formats[0]);
            assert!(!takes(&info, &whole(), &plain), "{what}");
        }
        let live = VideoInfo {
            is_live: true,
            ..good.clone()
        };
        assert!(!takes(&live, &whole(), &plain));

        // Picture and sound apart, and sound to convert: ffmpeg's work.
        let mut apart = good.clone();
        apart.formats.push(Format {
            format_id: "a".into(),
            kind: FormatKind::Audio,
            ext: "m4a".into(),
            ..muxed(cdn)
        });
        let two = Choice {
            video_format_id: Some("hd".into()),
            audio_format_id: Some("a".into()),
            format_id: None,
            ..whole()
        };
        assert!(!takes(&apart, &two, &plain));
        for format in [prism_video::AudioFormat::Mp3, prism_video::AudioFormat::M4a] {
            let sound = Choice {
                kind: ChoiceKind::Audio,
                audio_format: Some(format),
                ..whole()
            };
            assert!(!takes(&good, &sound, &plain), "{format:?}");
        }

        // Subtitles to embed.
        let mut spoken = good.clone();
        spoken.subtitles.push(SubtitleTrack {
            lang: "en".into(),
            formats: vec![SubtitleFormat {
                ext: "vtt".into(),
                url: "https://cdn.example.net/en.vtt".into(),
                ..SubtitleFormat::default()
            }],
            ..SubtitleTrack::default()
        });
        let subtitled = OutputOptions {
            embed_subtitles: true,
            ..plain.clone()
        };
        assert!(!takes(&spoken, &whole(), &subtitled));
        assert!(takes(&spoken, &whole(), &plain));

        // A file that is there is yt-dlp's to report, never replaced.
        std::fs::write(dir.path().join("Clip [1].mp4"), b"mine").unwrap();
        assert!(!takes(&good, &whole(), &plain));
    }

    #[test]
    fn the_spaces_cookies_never_take_the_fast_way() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = RequestContext {
            cookies: Some("session=s3cret".into()),
            ..RequestContext::default()
        };
        // On the page's own site the stream would want them: yt-dlp's job.
        let own = info(PAGE, "https://media.example.com/v.mp4");
        assert_eq!(planned(&own, &whole(), &output(dir.path()), &ctx), None);
        // Another server never sees them, whatever it is asked with.
        let other = info(PAGE, "https://cdn.example.net/v.mp4");
        let stream = planned(&other, &whole(), &output(dir.path()), &ctx).unwrap();
        let request = stream.request(dir.path(), &PrismSettings::default(), &PrismProxy::system());
        assert_eq!(request.cookies, None);
        assert!(!format!("{request:?}").contains("s3cret"));
        // What yt-dlp itself was given for the stream, without a Space's.
        let mut anonymous = own;
        anonymous.formats[0].cookies = Some("tt=1; Domain=.example.com; Path=/".into());
        let none = RequestContext::default();
        let stream = planned(&anonymous, &whole(), &output(dir.path()), &none).unwrap();
        let request = stream.request(dir.path(), &PrismSettings::default(), &PrismProxy::system());
        assert_eq!(request.cookies.as_deref(), Some("tt=1"));
    }

    #[test]
    fn the_spaces_connections_limit_and_proxy_apply() {
        let dir = tempfile::tempdir().unwrap();
        let mut video = info(PAGE, "https://cdn.example.net/v.mp4");
        video.formats[0].http_chunk_size = Some(10 << 20);
        video.formats[0].http_headers =
            [("User-Agent", "Site/1"), ("Referer", PAGE), ("X-Own", "1")]
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .into();
        let stream = planned(
            &video,
            &whole(),
            &output(dir.path()),
            &RequestContext::default(),
        )
        .unwrap();
        let settings = |connections, limit| PrismSettings {
            max_connections: connections,
            speed_limit_kib: limit,
            ..PrismSettings::default()
        };
        let proxy = PrismProxy {
            mode: PrismProxyMode::Manual,
            url: Some(Url::parse("http://proxy.local:3128").unwrap()),
            username: None,
            password: None,
            bypass: Vec::new(),
        };
        let request = stream.request(dir.path(), &settings(32, 500), &proxy);
        assert_eq!(request.connections, 16);
        assert_eq!(request.speed_limit, 500 * 1024);
        assert_eq!(request.max_request_size, Some(10 << 20));
        assert!(matches!(request.proxy, Some(ProxyConfig::Http { .. })));
        assert_eq!(request.user_agent.as_deref(), Some("Site/1"));
        assert_eq!(request.referer.as_deref(), Some(PAGE));
        assert_eq!(request.headers, [("X-Own".to_string(), "1".to_string())]);
        assert!(request.expect_file);
        let direct = PrismProxy {
            mode: PrismProxyMode::Direct,
            ..proxy
        };
        let request = stream.request(dir.path(), &settings(1, 0), &direct);
        assert_eq!((request.connections, request.speed_limit), (1, 0));
        assert_eq!(request.proxy, Some(ProxyConfig::None));
    }

    async fn fetch(
        stream: &DirectStream,
        dir: &Path,
        resume: Option<ResumeState>,
        token: &CancellationToken,
    ) -> Fetched {
        let request = stream.request(
            dir,
            &PrismSettings::default(),
            &PrismProxy {
                mode: PrismProxyMode::Direct,
                ..PrismProxy::system()
            },
        );
        stream
            .fetch(&engine(), request, resume, token, |_| {})
            .await
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_direct_file_arrives_whole() {
        let dir = tempfile::tempdir().unwrap();
        let data = body(3 << 20);
        let (url, _) = serve(data.clone(), Answer::File).await;
        let token = CancellationToken::new();
        let stream = stream(&url, dir.path());
        let Fetched::Saved(path) = fetch(&stream, dir.path(), None, &token).await else {
            panic!("the file is there");
        };
        assert_eq!(std::fs::read(path).unwrap(), *data);
        assert_eq!(files(dir.path()).len(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refusal_or_a_web_page_leaves_nothing_behind() {
        for answer in [Answer::Forbidden, Answer::WebPage, Answer::Expires] {
            let dir = tempfile::tempdir().unwrap();
            let (url, _) = serve(body(24 << 20), answer).await;
            let token = CancellationToken::new();
            let got = fetch(&stream(&url, dir.path()), dir.path(), None, &token).await;
            assert!(matches!(got, Fetched::Refused), "{got:?}");
            assert_eq!(files(dir.path()), Vec::<String>::new());
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_file_goes_on_where_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let data = body(12 << 20);
        let (url, sent) = serve(data.clone(), Answer::File).await;
        let video = stream(&url, dir.path());
        let token = CancellationToken::new();
        let stop = token.clone();
        let counter = sent.clone();
        tokio::spawn(async move {
            while counter.load(Ordering::SeqCst) < 3 << 20 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            stop.cancel();
        });
        let Fetched::Stopped(Some(state)) = fetch(&video, dir.path(), None, &token).await else {
            panic!("stopped with something to go on from");
        };
        let done = state.downloaded();
        assert!(done > 0);
        // What is stored names the page, not the signed stream.
        let page = Url::parse("http://127.0.0.1/watch").unwrap();
        let stored = video.checkpoint(*state, &page).unwrap();
        assert!(!stored.contains("s3cret"), "{stored}");
        // Another folder's or another video's checkpoint is not this one's.
        assert!(video.resume(Path::new("elsewhere"), &stored).is_none());
        assert!(video.resume(dir.path(), "{garbage").is_none());
        let mut other = video.clone();
        other.spec.file_name = "2.fhd.mp4".into();
        assert!(other.resume(dir.path(), &stored).is_none());

        // Signed anew: a later run has another address for the same file.
        let (url, sent) = serve(data.clone(), Answer::File).await;
        let video = stream(&url, dir.path());
        let state = video.resume(dir.path(), &stored).unwrap();
        let token = CancellationToken::new();
        let Fetched::Saved(path) = fetch(&video, dir.path(), Some(state), &token).await else {
            panic!("goes on");
        };
        assert_eq!(std::fs::read(path).unwrap(), *data);
        assert!(sent.load(Ordering::SeqCst) as u64 <= (12 << 20) - done + (1 << 20));
    }
}
