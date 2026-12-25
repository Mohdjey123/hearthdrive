//! Video in the sizes a connection can take, made by ffmpeg when it is
//! installed on the computer that holds the file.
//!
//! - Playback: a video is offered as an HLS stream in several qualities.
//!   Pieces are made when a player asks for them and kept for a while, so
//!   any moment can be jumped to and the quality can change between pieces.
//! - Small copies: videos in folders someone chose get a copy in
//!   "Optimized" there, for editing and for watching over slow connections.

use crate::state::SharedState;
use nexus_common::time::now_ms;
use nexus_common::kinds;
use nexus_common::types::FileEntry;
use nexus_common::{Code, NexusError, Result};
use nexus_database::{COPIES_FOLDER, OptimizeFolder, OptimizedCopy};
use nexus_storage::{ConflictPolicy, paths};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};

/// Seconds of video per piece.
pub const PIECE_SECS: u32 = 4;
/// Pieces a running conversion may be behind a request before a new one
/// starts at the requested place.
const NEAR: u32 = 4;
/// Pieces made ahead of the player.
const LEAD: u32 = 30;
/// Conversions for playback at the same time.
const MAX_RUNS: usize = 4;
/// A conversion nobody asked anything of for this long ends.
const IDLE_MS: i64 = 45_000;
/// How long a request waits for its piece (less than a device waits for an
/// answer from another).
const PIECE_WAIT: Duration = Duration::from_secs(18);
/// Disk space for pieces, and how long unused ones stay.
const PIECES_MAX: u64 = 6 * 1024 * 1024 * 1024;
const PIECES_KEEP: Duration = Duration::from_secs(3 * 24 * 60 * 60);
/// A video still being written is left alone for this long.
const SETTLE_MS: i64 = 30_000;
/// Heights small copies can have.
pub const COPY_HEIGHTS: [u32; 3] = [540, 720, 1080];

/// Qualities to watch in, and their bitrate in kbit/s.
const STEPS: [(u32, u32); 6] = [(2160, 18_000), (1440, 10_000), (1080, 6_000), (720, 3_000), (480, 1_400), (360, 700)];

/// Also offered through links: about what a free relay carries as it plays.
const LINK_CLASS: u32 = 240;
const LINK_KBPS: u32 = 240;

pub fn ffmpeg() -> Option<PathBuf> {
    static FOUND: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
            std::env::var_os("PATH")
                .and_then(|paths| std::env::split_paths(&paths).map(|p| p.join(exe)).find(|p| p.is_file()))
        })
        .clone()
}

fn command(exe: &Path, background: bool) -> Command {
    let mut cmd = Command::new(exe);
    cmd.kill_on_drop(true).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    // No console window; small copies give way to everything else.
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000 | if background { 0x0000_4000 } else { 0 });
    #[cfg(not(windows))]
    let _ = background;
    cmd.args(["-hide_banner", "-nostdin", "-nostats"]);
    cmd
}

/// Reads what ffmpeg says until it ends, keeping only the last part.
fn listen(child: &mut Child) -> tokio::task::JoinHandle<String> {
    let err = child.stderr.take();
    tokio::spawn(async move {
        let mut kept: Vec<u8> = Vec::new();
        let Some(mut err) = err else { return String::new() };
        let mut buf = [0u8; 4096];
        while let Ok(n) = err.read(&mut buf).await {
            if n == 0 {
                break;
            }
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > 8192 {
                kept.drain(..kept.len() - 4096);
            }
        }
        String::from_utf8_lossy(&kept).into_owned()
    })
}

// ---------------------------------------------------------------------------
// What is inside a video

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probe {
    pub duration_ms: u64,
    /// As shown (a phone video on its side is already turned).
    pub width: u32,
    pub height: u32,
    pub codec: String,
    /// The pixel format, such as `yuv420p`.
    pub pixels: String,
    pub fps: f64,
    pub hdr: bool,
    pub audio: Option<String>,
    /// Of the whole file, in kbit/s.
    pub kbps: u32,
}

impl Probe {
    /// The quality a video counts as: 1920x800 is a 1080p film, and so is a
    /// 1080x1920 phone video.
    pub fn class(&self) -> u32 {
        let (short, long) = (self.width.min(self.height), self.width.max(self.height));
        short.max(long * 9 / 16)
    }

    /// The size a quality has for this video.
    pub fn size_at(&self, class: u32) -> (u32, u32) {
        let own = self.class().max(1);
        let even = |v: u32| ((v as f64 * class.min(own) as f64 / own as f64 / 2.0).round() as u32 * 2).max(2);
        (even(self.width), even(self.height))
    }

    pub fn kbps_at(&self, class: u32) -> u32 {
        if class == LINK_CLASS && self.class() > class {
            return LINK_KBPS;
        }
        let base = STEPS.iter().rev().find(|(h, _)| *h >= class).map(|(h, k)| k * class / h).unwrap_or(STEPS[0].1);
        if self.fps > 35.0 { base * 14 / 10 } else { base }
    }

    pub fn sound_kbps(&self, class: u32) -> u32 {
        if class == LINK_CLASS && self.class() > class { 64 } else { 128 }
    }

    /// Pictures a second of what is played.
    fn fps_at(&self, class: u32) -> f64 {
        let top = if class == LINK_CLASS && self.class() > class { 30.0 } else { 60.0 };
        if self.fps > top * 1.01 {
            self.fps / (self.fps / top - 0.01).ceil()
        } else if self.fps >= 5.0 {
            self.fps
        } else {
            30.0
        }
    }

    /// Qualities to offer through a link, best first.
    pub fn link_qualities(&self, hardware: bool) -> Vec<u32> {
        let mut list = self.qualities(hardware);
        if self.class() as f64 > LINK_CLASS as f64 * 1.15 {
            list.push(LINK_CLASS);
        }
        list
    }

    /// Qualities to offer, best first.
    pub fn qualities(&self, hardware: bool) -> Vec<u32> {
        let own = self.class();
        let top = if hardware { 2160 } else { 1080 };
        let mut list: Vec<u32> = STEPS.iter().map(|(h, _)| *h).filter(|h| *h <= top && *h as f64 <= own as f64 * 1.05).collect();
        let best = list.first().copied().unwrap_or(0);
        if own < top && own as f64 > best as f64 * 1.15 {
            list.insert(0, own);
        }
        list
    }

    pub fn pieces(&self) -> u32 {
        (self.duration_ms.saturating_sub(100).div_ceil(PIECE_SECS as u64 * 1000) as u32).max(1)
    }
}

/// Reads what `ffmpeg -i` says about a file.
fn parse_probe(text: &str) -> Option<Probe> {
    let mut p = Probe::default();
    let mut turned = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Duration: ") {
            let time = rest.split(',').next()?.trim();
            let mut secs = 0f64;
            for part in time.split(':') {
                secs = secs * 60.0 + part.parse::<f64>().unwrap_or(0.0);
            }
            p.duration_ms = (secs * 1000.0) as u64;
            p.kbps = rest
                .split("bitrate: ")
                .nth(1)
                .and_then(|b| b.split_whitespace().next())
                .and_then(|b| b.parse().ok())
                .unwrap_or(0);
        } else if line.starts_with("Stream #") {
            if let Some((_, v)) = line.split_once(": Video: ") {
                if p.width > 0 || line.contains("(attached pic)") {
                    continue;
                }
                p.codec = v.split([' ', ',']).next().unwrap_or_default().to_string();
                p.hdr = v.contains("smpte2084") || v.contains("arib-std-b67");
                // The pixel format follows the codec; its details are in
                // brackets, which can hold commas.
                let mut depth = 0;
                let fields: Vec<&str> = v
                    .split(|c: char| {
                        match c {
                            '(' => depth += 1,
                            ')' => depth -= 1,
                            _ => {}
                        }
                        c == ',' && depth == 0
                    })
                    .map(str::trim)
                    .collect();
                p.pixels = fields.get(1).and_then(|f| f.split('(').next()).unwrap_or_default().trim().to_string();
                for f in fields.iter().skip(1) {
                    if let Some((w, h)) = f.split(' ').next().and_then(|s| s.split_once('x'))
                        && let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>())
                        && (16..=16384).contains(&w)
                        && (16..=16384).contains(&h)
                    {
                        (p.width, p.height) = (w, h);
                    } else if let Some(fps) = f.strip_suffix(" fps") {
                        p.fps = fps.parse().unwrap_or(0.0);
                    }
                }
            } else if let Some((_, a)) = line.split_once(": Audio: ")
                && p.audio.is_none()
            {
                p.audio = Some(a.split([' ', ',']).next().unwrap_or_default().to_string());
            }
        } else if let Some(r) = line.strip_prefix("displaymatrix: rotation of ") {
            let degrees = r.split_whitespace().next().and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
            turned = (degrees.abs().round() as i64 % 180) == 90;
        }
    }
    if turned {
        std::mem::swap(&mut p.width, &mut p.height);
    }
    (p.width > 0 && p.duration_ms > 0).then_some(p)
}

pub async fn probe_path(path: &Path) -> Result<Probe> {
    let exe = ffmpeg().ok_or_else(|| Code::FfmpegMissing.error())?;
    let mut cmd = command(&exe, false);
    cmd.arg("-i").arg(path);
    let out = tokio::time::timeout(Duration::from_secs(20), cmd.output())
        .await
        .map_err(|_| NexusError::Unavailable("Reading the video took too long".into()))??;
    parse_probe(&String::from_utf8_lossy(&out.stderr)).ok_or_else(|| NexusError::invalid("This is not a video ffmpeg can read"))
}

// ---------------------------------------------------------------------------
// Encoding

#[derive(Debug, Clone, Copy, PartialEq)]
enum Encoder {
    Nvenc,
    Qsv,
    Amf,
    VideoToolbox,
    X264,
}

impl Encoder {
    /// How ffmpeg reads the video with the same card. Naming NVIDIA's way
    /// saves trying the others first (0.4 s before the first picture).
    fn reading(self) -> &'static [&'static str] {
        match self {
            Self::X264 => &[],
            Self::Nvenc => &["-hwaccel", "cuda"],
            _ => &["-hwaccel", "auto"],
        }
    }

    fn args(self, kbps: u32) -> Vec<String> {
        let (rate, max, buf) = (format!("{kbps}k"), format!("{}k", kbps * 3 / 2), format!("{}k", kbps * 2));
        let fixed: &[&str] = match self {
            Self::Nvenc => &["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-forced-idr", "1"],
            Self::Qsv => &["-c:v", "h264_qsv", "-preset", "veryfast", "-forced_idr", "1"],
            Self::Amf => &["-c:v", "h264_amf", "-quality", "balanced", "-rc", "vbr_peak", "-forced_idr", "1"],
            Self::VideoToolbox => &["-c:v", "h264_videotoolbox"],
            Self::X264 => &["-c:v", "libx264", "-preset", "veryfast", "-crf", "22"],
        };
        let mut out: Vec<String> = fixed.iter().map(|s| s.to_string()).collect();
        if self != Self::X264 {
            out.extend(["-b:v".into(), rate]);
        }
        out.extend(["-maxrate".into(), max, "-bufsize".into(), buf, "-profile:v".into(), "high".into()]);
        out
    }
}

/// The fastest encoder that works here: a graphics card's when there is one.
async fn encoder() -> Encoder {
    static FOUND: tokio::sync::OnceCell<Encoder> = tokio::sync::OnceCell::const_new();
    *FOUND
        .get_or_init(|| async {
            let Some(exe) = ffmpeg() else { return Encoder::X264 };
            let candidates: &[Encoder] = if cfg!(target_os = "macos") {
                &[Encoder::VideoToolbox]
            } else {
                &[Encoder::Nvenc, Encoder::Qsv, Encoder::Amf]
            };
            for e in candidates {
                let mut cmd = command(&exe, false);
                cmd.args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30", "-t", "0.5", "-pix_fmt", "yuv420p"])
                    .args(e.args(3000))
                    .args(["-f", "null", "-"]);
                if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(10), cmd.output()).await
                    && out.status.success()
                {
                    tracing::info!(encoder = ?e, "videos are converted by the graphics card");
                    return *e;
                }
            }
            Encoder::X264
        })
        .await
}

pub async fn hardware() -> bool {
    encoder().await != Encoder::X264
}

/// Whether this ffmpeg can turn HDR colours into ordinary ones.
async fn can_tonemap(exe: &Path) -> bool {
    static FOUND: tokio::sync::OnceCell<bool> = tokio::sync::OnceCell::const_new();
    *FOUND
        .get_or_init(|| async {
            let mut cmd = command(exe, false);
            cmd.arg("-filters").stdout(Stdio::piped());
            cmd.output().await.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(" zscale "))
        })
        .await
}

/// Resizes (and brings HDR down to what every screen shows).
fn picture_filter(p: &Probe, class: u32, tonemap: bool) -> String {
    let (w, h) = p.size_at(class);
    let mut f = format!("scale={w}:{h}:flags=bicubic,setsar=1");
    if p.hdr && tonemap {
        f.push_str(",zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv");
    }
    f.push_str(",format=yuv420p");
    f
}

/// The last thing ffmpeg complained about, for people.
fn complaint(said: &str) -> String {
    let line = said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("ffmpeg stopped");
    line.chars().take(300).collect()
}

// ---------------------------------------------------------------------------
// State

/// A video being copied right now.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Working {
    #[serde(skip)]
    pub root_id: String,
    #[serde(skip)]
    pub path: String,
    pub name: String,
    /// 0 to 1.
    pub progress: f64,
}

#[derive(Default)]
pub struct VideoControl {
    probes: Mutex<HashMap<String, (Option<i64>, Arc<Probe>)>>,
    runs: Mutex<Vec<Arc<Run>>>,
    /// Videos the graphics card could not do.
    software: Mutex<HashSet<String>>,
    /// A folder was turned on or changed.
    pub wake: tokio::sync::Notify,
    working: Mutex<Option<Working>>,
    /// Copies new videos at once, without letting them settle (tests).
    pub no_wait: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl VideoControl {
    pub fn working(&self) -> Option<Working> {
        lock(&self.working).clone()
    }
}

/// Where a file is on disk, if its storage is there.
async fn on_disk(s: &SharedState, file: &FileEntry) -> Result<PathBuf> {
    let root = s.db.get_root(&file.root_id).await?;
    s.storage.ensure_online(&root)?;
    s.storage.resolve(&root, &file.relative_path)
}

pub async fn probe(s: &SharedState, file: &FileEntry) -> Result<Arc<Probe>> {
    if let Some((at, p)) = lock(&s.video.probes).get(&file.id)
        && *at == file.modified_at
    {
        return Ok(p.clone());
    }
    let p = Arc::new(probe_path(&on_disk(s, file).await?).await?);
    let mut probes = lock(&s.video.probes);
    if probes.len() > 2000 {
        probes.clear();
    }
    probes.insert(file.id.clone(), (file.modified_at, p.clone()));
    Ok(p)
}

/// The small copy of a video, when there is a current one.
pub async fn copy_of(s: &SharedState, file: &FileEntry) -> Option<(FileEntry, u32)> {
    let made = s.db.optimized(&file.id).await.ok()??;
    if made.status != "done" || made.modified_at != file.modified_at {
        return None;
    }
    let copy = s.db.get_file(made.copy_id.as_deref()?).await.ok()?;
    on_disk(s, &copy).await.ok()?;
    Some((copy, made.height? as u32))
}

// ---------------------------------------------------------------------------
// Playback

/// One ffmpeg making the pieces `start..end` of a video in one quality.
struct Run {
    dir: PathBuf,
    start: u32,
    end: u32,
    /// The first piece not made yet.
    next: AtomicU32,
    /// The last piece a player asked for.
    wanted: AtomicU32,
    touched: AtomicI64,
    over: AtomicBool,
    stop: tokio::sync::Notify,
}

impl Run {
    fn advance(&self) {
        let mut n = self.next.load(Ordering::Relaxed);
        while n < self.end && piece_path(&self.dir, n).exists() {
            n += 1;
        }
        self.next.store(n, Ordering::Relaxed);
    }

    fn covers(&self, dir: &Path, n: u32) -> bool {
        !self.over.load(Ordering::Relaxed)
            && self.dir == dir
            && (self.start..self.end).contains(&n)
            && n <= self.next.load(Ordering::Relaxed) + NEAR
    }

    fn touch(&self, n: u32) {
        self.wanted.fetch_max(n, Ordering::Relaxed);
        self.touched.store(now_ms(), Ordering::Relaxed);
    }
}

fn piece_path(dir: &Path, n: u32) -> PathBuf {
    dir.join(format!("{n}.ts"))
}

fn pieces_dir(s: &SharedState) -> PathBuf {
    s.data_dir.join("video").join("play")
}

/// The list of qualities (HLS "master" playlist).
pub fn master_playlist(p: &Probe, hardware: bool, ticket: &str) -> String {
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
    for class in p.qualities(hardware) {
        let (w, h) = p.size_at(class);
        let kbps = p.kbps_at(class) + 128;
        out.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH={},AVERAGE-BANDWIDTH={},RESOLUTION={w}x{h},NAME=\"{class}p\"\nhls?v={class}&ticket={ticket}\n",
            kbps * 1500,
            kbps * 1000
        ));
    }
    out
}

/// The pieces of one quality.
pub fn quality_playlist(p: &Probe, class: u32, ticket: &str) -> String {
    let n = p.pieces();
    let mut out = format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{PIECE_SECS}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n");
    let total = p.duration_ms as f64 / 1000.0;
    for i in 0..n {
        let len = if i + 1 == n { (total - (i * PIECE_SECS) as f64).clamp(0.1, PIECE_SECS as f64) } else { PIECE_SECS as f64 };
        out.push_str(&format!("#EXTINF:{len:.3},\nhls?v={class}&n={i}&ticket={ticket}\n"));
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

/// Piece `n` of a video in one quality, made now if it is not there yet.
pub async fn piece(s: &SharedState, file: &FileEntry, class: u32, n: u32) -> Result<PathBuf> {
    let p = probe(s, file).await?;
    if n >= p.pieces() || !p.link_qualities(true).contains(&class) {
        return Err(NexusError::NotFound("Part of the video".into()));
    }
    let dir = pieces_dir(s).join(format!("{}-{}", file.id, file.modified_at.unwrap_or(0))).join(class.to_string());
    let path = piece_path(&dir, n);
    for run in lock(&s.video.runs).iter().filter(|r| r.covers(&dir, n)) {
        run.touch(n);
    }
    if path.exists() {
        return Ok(path);
    }
    tokio::fs::create_dir_all(&dir).await?;
    let deadline = Instant::now() + PIECE_WAIT;
    for _ in 0..2 {
        let run = start_or_join(s, file, &p, &dir, class, n).await?;
        while Instant::now() < deadline {
            let over = run.over.load(Ordering::Relaxed);
            if path.exists() {
                return Ok(path);
            }
            if over {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
    Err(NexusError::Unavailable("This part of the video is not ready yet".into()))
}

async fn start_or_join(s: &SharedState, file: &FileEntry, p: &Arc<Probe>, dir: &Path, class: u32, n: u32) -> Result<Arc<Run>> {
    let join = |runs: &[Arc<Run>]| runs.iter().find(|r| r.covers(dir, n)).cloned();
    if let Some(run) = join(&lock(&s.video.runs)) {
        run.touch(n);
        return Ok(run);
    }
    let exe = ffmpeg().ok_or_else(|| Code::FfmpegMissing.error())?;
    // A small copy is much quicker to read than the video itself.
    let input = match copy_of(s, file).await {
        Some((copy, height)) if height >= class => on_disk(s, &copy).await?,
        _ => on_disk(s, file).await?,
    };
    let software = lock(&s.video.software).contains(&file.id);
    let enc = if software { Encoder::X264 } else { encoder().await };
    let tonemap = p.hdr && can_tonemap(&exe).await;

    let mut runs = lock(&s.video.runs);
    if let Some(run) = join(&runs) {
        run.touch(n);
        return Ok(run);
    }
    // Up to the next piece that is there already.
    let end = (n + 1..p.pieces()).find(|i| piece_path(dir, *i).exists()).unwrap_or(p.pieces());
    let from = (n * PIECE_SECS) as f64;
    let to = ((end * PIECE_SECS) as f64).min(p.duration_ms as f64 / 1000.0);
    let fps = p.fps_at(class);

    let mut cmd = command(&exe, false);
    cmd.current_dir(dir).args(["-v", "error"]);
    cmd.args(enc.reading());
    if n > 0 {
        cmd.arg("-ss").arg(format!("{from:.3}"));
    }
    cmd.arg("-i").arg(&input);
    // Every moment has a picture, so each piece starts where the list says
    // it does: gaps are filled and the last picture stays to the end.
    let filter = format!("fps={fps}:start_time=0,{},tpad=stop=-1:stop_mode=clone", picture_filter(p, class, tonemap));
    cmd.args(["-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn", "-map_metadata", "-1", "-map_chapters", "-1"])
        .args(["-t", &format!("{:.3}", to - from), "-vf", &filter])
        .args(enc.args(p.kbps_at(class)))
        .args(["-force_key_frames", &format!("expr:gte(t,n_forced*{PIECE_SECS})")])
        .args(["-c:a", "aac", "-b:a", &format!("{}k", p.sound_kbps(class)), "-ac", "2", "-ar", "48000"])
        // Times stay above zero, so no run shifts them.
        .args(["-output_ts_offset", &format!("{:.3}", from + 10.0)])
        .args(["-f", "hls", "-hls_time", &PIECE_SECS.to_string(), "-hls_list_size", "0", "-hls_segment_type", "mpegts"])
        .args(["-hls_flags", "temp_file", "-start_number", &n.to_string(), "-hls_segment_filename", "%d.ts"])
        .arg(format!("run-{n}.m3u8"));
    let mut child = cmd.spawn().map_err(|e| NexusError::Unavailable(format!("ffmpeg did not start: {e}")))?;
    let said = listen(&mut child);
    let run = Arc::new(Run {
        dir: dir.to_path_buf(),
        start: n,
        end,
        next: AtomicU32::new(n),
        wanted: AtomicU32::new(n),
        touched: AtomicI64::new(now_ms()),
        over: AtomicBool::new(false),
        stop: tokio::sync::Notify::new(),
    });
    if runs.len() >= MAX_RUNS
        && let Some(oldest) = runs.iter().min_by_key(|r| r.touched.load(Ordering::Relaxed))
    {
        oldest.stop.notify_one();
    }
    // After a jump or a change of quality, the run before it only slows this
    // one down. One that is well ahead of its viewer can stop: if somebody
    // still watches there, it starts again long before they get to its end.
    for r in runs.iter().filter(|r| r.dir.parent() == dir.parent()) {
        if r.next.load(Ordering::Relaxed) > r.wanted.load(Ordering::Relaxed) + 2 {
            r.stop.notify_one();
        }
    }
    runs.push(run.clone());
    drop(runs);
    tracing::debug!(file = %file.relative_path, class, from = n, end, encoder = ?enc, "converting for playback");
    let (state, me, id) = (s.clone(), run.clone(), file.id.clone());
    tokio::spawn(async move {
        let ended_well = loop {
            tokio::select! {
                status = child.wait() => break status.is_ok_and(|st| st.success()),
                _ = me.stop.notified() => break true,
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
            me.advance();
            if me.next.load(Ordering::Relaxed) > me.wanted.load(Ordering::Relaxed) + LEAD
                || now_ms() - me.touched.load(Ordering::Relaxed) > IDLE_MS
            {
                break true;
            }
        };
        let _ = child.kill().await;
        me.advance();
        if !ended_well {
            let said = said.await.unwrap_or_default();
            tracing::warn!(encoder = ?enc, why = %complaint(&said), "converting a video failed");
            if enc != Encoder::X264 {
                lock(&state.video.software).insert(id);
            }
        }
        me.over.store(true, Ordering::Relaxed);
        lock(&state.video.runs).retain(|r| !Arc::ptr_eq(r, &me));
        sweep(&state).await;
    });
    Ok(run)
}

/// Deletes pieces nobody used for a while, and the oldest over the limit.
async fn sweep(s: &SharedState) {
    let busy: Vec<PathBuf> = lock(&s.video.runs).iter().map(|r| r.dir.clone()).collect();
    let base = pieces_dir(s);
    let _ = tokio::task::spawn_blocking(move || sweep_dir(&base, &busy, PIECES_MAX, PIECES_KEEP)).await;
}

fn sweep_dir(base: &Path, busy: &[PathBuf], max: u64, keep: Duration) {
    let folders = |p: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(p).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default()
    };
    let mut found = Vec::new();
    for dir in folders(base).iter().flat_map(|v| folders(v)) {
        let (mut size, mut used) = (0u64, std::time::SystemTime::UNIX_EPOCH);
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if let Ok(m) = f.metadata() {
                size += m.len();
                used = used.max(m.modified().unwrap_or(used));
            }
        }
        found.push((used, size, dir));
    }
    found.sort();
    let mut total: u64 = found.iter().map(|f| f.1).sum();
    for (used, size, dir) in found {
        let old = used.elapsed().is_ok_and(|a| a > keep);
        if busy.contains(&dir) || !(old || total > max) {
            continue;
        }
        if std::fs::remove_dir_all(&dir).is_ok() {
            total -= size;
            // The video's own folder, once it is empty.
            let _ = dir.parent().map(std::fs::remove_dir);
        }
    }
}

// ---------------------------------------------------------------------------
// Small copies

/// Makes the copies, one at a time.
pub fn spawn(state: SharedState) {
    if ffmpeg().is_none() {
        return;
    }
    tokio::spawn(async move {
        sweep(&state).await;
        let mut events = state.events.subscribe();
        loop {
            while copy_next(&state).await {}
            let changed = async {
                loop {
                    match events.recv().await {
                        Ok(nexus_common::events::Event::FileCreated { .. })
                        | Ok(nexus_common::events::Event::FileModified { .. })
                        | Ok(nexus_common::events::Event::ScanCompleted { .. }) => break,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => std::future::pending::<()>().await,
                        _ => {}
                    }
                }
                // Until the new file has settled.
                tokio::time::sleep(Duration::from_millis(SETTLE_MS as u64 + 2000)).await;
            };
            tokio::select! {
                _ = changed => {}
                _ = state.video.wake.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(300)) => {}
            }
        }
    });
}

/// Makes one copy. False when there is nothing (more) to do now.
async fn copy_next(s: &SharedState) -> bool {
    let folders = match s.db.optimize_folders().await {
        Ok(f) if !f.is_empty() => f,
        _ => return false,
    };
    if tokio::task::spawn_blocking(crate::power::on_battery).await.unwrap_or(false) {
        return false;
    }
    let settle = if s.video.no_wait.load(Ordering::Relaxed) { -1000 } else { SETTLE_MS };
    for folder in folders {
        let file = match s.db.next_to_optimize(&folder, kinds::VIDEO, now_ms() - settle).await {
            Ok(Some(f)) => f,
            Ok(None) => continue,
            Err(e) => {
                tracing::warn!(error = %e, "could not list videos to copy");
                continue;
            }
        };
        // Storage that is not there now is tried again later.
        if on_disk(s, &file).await.is_err() {
            continue;
        }
        let before = s.db.optimized(&file.id).await.ok().flatten();
        let made = make_copy(s, &folder, &file, before.as_ref()).await;
        *lock(&s.video.working) = None;
        let mut row = OptimizedCopy {
            file_id: file.id.clone(),
            modified_at: file.modified_at,
            status: "failed".into(),
            copy_id: before.and_then(|b| b.copy_id),
            height: None,
            error: None,
        };
        match made {
            Ok(Made::Copy { id, height }) => {
                row.status = "done".into();
                row.copy_id = Some(id);
                row.height = Some(height as i64);
            }
            Ok(Made::SmallAlready) => row.status = "small".into(),
            Ok(Made::Stopped) => return true,
            // The disk is full or read-only: nothing to do with this video.
            Err(NexusError::InsufficientStorage(e)) => {
                tracing::warn!(error = %e, "no room for small copies of videos");
                continue;
            }
            Err(e) => {
                tracing::warn!(error = %e, file = %file.relative_path, "could not make a small copy");
                row.error = Some(e.to_string());
            }
        }
        if let Err(e) = s.db.save_optimized(&file.root_id, &row, now_ms()).await {
            tracing::warn!(error = %e, "could not record a small copy");
            return false;
        }
        return true;
    }
    false
}

enum Made {
    Copy { id: String, height: u32 },
    SmallAlready,
    /// The folder was turned off meanwhile.
    Stopped,
}

/// Where a video's copy goes: the same place below "Optimized", with the
/// video's own name, so an editing program finds the original by it.
fn copy_place(folder: &str, file: &FileEntry) -> (String, [String; 2]) {
    let below = file.parent_path.get(folder.len()..).unwrap_or("").trim_matches('/');
    let parent = paths::join(&paths::join(folder, COPIES_FOLDER), below).trim_end_matches('/').to_string();
    let stem = file.filename.rsplit_once('.').map(|(s, _)| s).unwrap_or(&file.filename);
    (parent, [format!("{stem}.mp4"), format!("{}.mp4", file.filename)])
}

async fn make_copy(s: &SharedState, folder: &OptimizeFolder, file: &FileEntry, before: Option<&OptimizedCopy>) -> Result<Made> {
    let exe = ffmpeg().ok_or_else(|| Code::FfmpegMissing.error())?;
    let input = on_disk(s, file).await?;
    let p = probe(s, file).await?;
    let height = (folder.height as u32).min(p.class());
    let kbps = p.kbps_at(height);
    let small_enough = p.kbps_at(folder.height as u32) * 13 / 10;
    if p.codec == "h264" && p.class() <= folder.height as u32 * 21 / 20 && p.kbps < small_enough {
        return Ok(Made::SmallAlready);
    }

    // Our own earlier copy is replaced; nothing else ever is.
    let (parent, names) = copy_place(&folder.path, file);
    let ours = before.and_then(|b| b.copy_id.as_deref());
    let root = s.db.get_root(&file.root_id).await?;
    let mut place = (names[1].clone(), ConflictPolicy::Rename);
    for name in &names {
        let rel = paths::join(&parent, name);
        let there = s.db.get_file_by_path(&root.id, &rel).await?;
        if there.as_ref().is_some_and(|f| Some(f.id.as_str()) == ours) {
            place = (name.clone(), ConflictPolicy::Replace);
            break;
        }
        if there.is_none() && tokio::fs::symlink_metadata(s.storage.resolve(&root, &rel)?).await.is_err() {
            place = (name.clone(), ConflictPolicy::Rename);
            break;
        }
    }
    let about = kbps as u64 * p.duration_ms / 8;
    let target = s.storage.prepare_upload_at(&root.id, &parent, &place.0, Some(about), None, true).await?;

    let set_progress = |progress: f64| {
        *lock(&s.video.working) = Some(Working {
            root_id: file.root_id.clone(),
            path: file.relative_path.clone(),
            name: file.filename.clone(),
            progress,
        });
    };
    let tonemap = p.hdr && can_tonemap(&exe).await;
    let mut enc = encoder().await;
    let done = loop {
        set_progress(0.0);
        let mut cmd = command(&exe, true);
        cmd.args(["-v", "error", "-y", "-progress", "pipe:1"]).stdout(Stdio::piped());
        cmd.args(enc.reading());
        cmd.arg("-i")
            .arg(&input)
            // Every sound track, and times and timecode as they are, so the
            // copy can stand in for the original on a timeline.
            .args(["-map", "0:v:0", "-map", "0:a?", "-map_metadata", "0", "-vf", &picture_filter(&p, height, tonemap)])
            .args(enc.args(kbps))
            .args(["-g", &(p.fps.round().clamp(10.0, 60.0) as u32).to_string()])
            .args(["-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart", "-f", "mp4"])
            .arg(&target.staging);
        let mut child = cmd.spawn().map_err(|e| NexusError::Unavailable(format!("ffmpeg did not start: {e}")))?;
        let said = listen(&mut child);
        let mut lines = child.stdout.take().map(|o| BufReader::new(o).lines());
        let mut checked = Instant::now();
        let status = loop {
            let line = match lines.as_mut() {
                Some(l) => l.next_line().await.ok().flatten(),
                None => None,
            };
            let Some(line) = line else { break child.wait().await? };
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()) {
                set_progress((us / 1000.0 / p.duration_ms as f64).clamp(0.0, 1.0));
            }
            if checked.elapsed() > Duration::from_secs(2) {
                checked = Instant::now();
                if s.db.optimize_folder(&folder.folder_id).await?.is_none() {
                    let _ = child.kill().await;
                    let _ = tokio::fs::remove_file(&target.staging).await;
                    return Ok(Made::Stopped);
                }
            }
        };
        if status.success() {
            break Ok(());
        }
        let why = complaint(&said.await.unwrap_or_default());
        if enc == Encoder::X264 {
            break Err(NexusError::invalid(why));
        }
        tracing::info!(%why, "the graphics card could not convert a video; trying without it");
        enc = Encoder::X264;
    };
    // A copy that misses part of the video is no copy.
    let checked = match done {
        Ok(()) => match probe_path(&target.staging).await {
            Ok(c) if c.duration_ms.abs_diff(p.duration_ms) <= 1000 + p.duration_ms / 50 => Ok(()),
            Ok(_) => Err(NexusError::invalid("The copy came out shorter than the video. The video may be damaged.")),
            Err(e) => Err(e),
        },
        Err(e) => Err(e),
    };
    let placed = match checked {
        Ok(()) => s.storage.commit_upload(&target, place.1).await,
        Err(e) => Err(e),
    };
    let rel = match placed {
        Ok(rel) => rel,
        Err(e) => {
            let _ = tokio::fs::remove_file(&target.staging).await;
            return Err(e);
        }
    };
    s.indexer.reindex_path(&root, &rel).await?;
    let copy = s.db.get_file_by_path(&root.id, &rel).await?.ok_or_else(|| NexusError::NotFound("The copy".into()))?;
    tracing::info!(file = %file.relative_path, copy = %rel, from = file.size, to = copy.size, "made a small copy of a video");
    Ok(Made::Copy { id: copy.id, height })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: &str = r#"Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'IMG_1.MOV':
  Metadata:
    major_brand     : qt
  Duration: 00:01:02.50, start: 0.000000, bitrate: 52135 kb/s
  Stream #0:0[0x1](und): Video: hevc (Main 10) (hvc1 / 0x31637668), yuv420p10le(tv, bt2020nc/bt2020/arib-std-b67), 3840x2160, 51909 kb/s, 29.98 fps, 29.97 tbr, 600 tbn (default)
      Side data:
        displaymatrix: rotation of -90.00 degrees
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, stereo, fltp, 183 kb/s (default)
At least one output file must be specified"#;

    fn sized(width: u32, height: u32) -> Probe {
        Probe { width, height, duration_ms: 10_000, fps: 25.0, ..Default::default() }
    }

    #[test]
    fn reads_what_ffmpeg_says() {
        let p = parse_probe(PHONE).unwrap();
        assert_eq!((p.width, p.height), (2160, 3840));
        assert_eq!((p.duration_ms, p.kbps), (62_500, 52_135));
        assert_eq!((p.codec.as_str(), p.pixels.as_str(), p.audio.as_deref()), ("hevc", "yuv420p10le", Some("aac")));
        assert!(p.hdr && (p.fps - 29.98).abs() < 0.001);
        let song = "Duration: 00:03:00.00, start: 0, bitrate: 320 kb/s\n Stream #0:1: Video: mjpeg, yuvj420p, 500x500, 90k tbr (attached pic)";
        assert_eq!(parse_probe(song), None);
    }

    #[test]
    fn offers_qualities_that_fit() {
        assert_eq!(sized(1920, 800).qualities(false), [1080, 720, 480, 360]);
        assert_eq!(sized(3840, 2160).qualities(false), [1080, 720, 480, 360]);
        assert_eq!(sized(2160, 3840).qualities(true)[0], 2160);
        assert_eq!(sized(720, 576).qualities(true), [576, 480, 360]);
        assert_eq!(sized(320, 180).qualities(true), [180]);
        assert_eq!(sized(1920, 800).link_qualities(false), [1080, 720, 480, 360, 240]);
        assert_eq!(sized(320, 180).link_qualities(false), [180]);
        assert_eq!((sized(1920, 1080).kbps_at(240), sized(1920, 1080).sound_kbps(240)), (240, 64));
        let fast = Probe { fps: 59.94, ..sized(1920, 1080) };
        assert!((fast.fps_at(240) - 29.97).abs() < 0.01 && (fast.fps_at(720) - 59.94).abs() < 0.01);
        assert_eq!(sized(1920, 800).size_at(720), (1280, 534));
        assert_eq!(sized(1080, 1920).size_at(720), (720, 1280));
        assert!(sized(720, 576).kbps_at(576) > 1400 && sized(720, 576).kbps_at(576) < 3000);
    }

    #[test]
    fn lists_every_piece() {
        let p = sized(1280, 720);
        assert_eq!(p.pieces(), 3);
        let list = quality_playlist(&p, 720, "T");
        assert!(list.contains("#EXTINF:2.000,\nhls?v=720&n=2&ticket=T\n#EXT-X-ENDLIST"), "{list}");
        // A sliver at the end gets no piece of its own.
        assert_eq!(Probe { duration_ms: 8_050, ..p }.pieces(), 2);
    }

    #[test]
    fn copies_keep_their_place_and_name() {
        let file = |parent: &str, name: &str| FileEntry {
            id: "x".into(),
            root_id: "r".into(),
            relative_path: format!("{parent}/{name}"),
            parent_path: parent.into(),
            filename: name.into(),
            is_dir: false,
            extension: None,
            mime_type: None,
            size: 1,
            created_at: None,
            modified_at: None,
            content_hash: None,
            indexed_at: 0,
            availability: nexus_common::types::Availability::Online,
        };
        let (parent, names) = copy_place("Film", &file("Film", "A001.mov"));
        assert_eq!((parent.as_str(), names), ("Film/Optimized", ["A001.mp4".to_string(), "A001.mov.mp4".to_string()]));
        assert_eq!(copy_place("Film", &file("Film/Day 1/B", "A.mxf")).0, "Film/Optimized/Day 1/B");
    }

    #[test]
    fn old_pieces_go_first() {
        let dir = tempfile::tempdir().unwrap();
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            let d = dir.path().join(name).join("720");
            std::fs::create_dir_all(&d).unwrap();
            let f = std::fs::File::create(d.join("0.ts")).unwrap();
            f.set_len(100).unwrap();
            f.set_modified(std::time::SystemTime::now() - Duration::from_secs(1000 - i as u64 * 100)).unwrap();
        }
        let busy = [dir.path().join("a").join("720")];
        sweep_dir(dir.path(), &busy, 200, Duration::from_secs(5000));
        assert!(dir.path().join("a").exists() && !dir.path().join("b").exists() && dir.path().join("c").exists());
        sweep_dir(dir.path(), &[], 1000, Duration::from_secs(5));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
