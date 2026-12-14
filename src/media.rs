//! Підготовка аудіо для розпізнавання: завантаження за URL (yt-dlp, лише звукова доріжка),
//! конвертування будь-якого аудіо чи відео в компактний Opus 16 кГц моно і нарізка на частини.
//! Година мовлення займає ~14 МБ замість сотень мегабайтів чи гігабайтів відео.

use crate::tools::{self, Tool};
use serde::Deserialize;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

/// Бітрейт мовлення: Opus 32 кбіт/с моно 16 кГц, ~14 МБ на годину.
pub const SPEECH_BITRATE: &str = "32k";

#[derive(Clone, Debug, Default)]
pub struct MediaInfo {
    pub title: String,
    pub description: String,
    pub uploader: String,
    pub url: String,
    pub duration_s: f64,
}

#[derive(Deserialize, Default)]
struct YtInfo {
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    uploader: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    webpage_url: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    filepath: Option<String>,
    #[serde(default, rename = "_filename")]
    filename: Option<String>,
}

pub type Progress<'a> = &'a dyn Fn(f32, &str);

fn need(tool: Tool) -> Result<PathBuf, String> {
    tools::find(tool).ok_or_else(|| format!("{} not found", tool.exe()))
}

/// Тривалість медіафайлу, с.
pub fn duration(path: &Path) -> Result<f64, String> {
    let probe = need(Tool::Ffprobe)?;
    let out = tools::command(&probe)
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1"])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().map_err(|_| {
        let err = String::from_utf8_lossy(&out.stderr);
        format!("ffprobe: {}", err.lines().last().unwrap_or("unknown format"))
    })
}

/// Кількість аудіоканалів першої звукової доріжки.
pub fn channels(path: &Path) -> Result<u32, String> {
    let probe = need(Tool::Ffprobe)?;
    let out = tools::command(&probe)
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=channels", "-of", "default=nw=1:nk=1"])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    String::from_utf8_lossy(&out.stdout).trim().parse::<u32>().map_err(|_| "ffprobe: no audio stream".to_string())
}

/// Декодує звук у 16 кГц моно f32 для Whisper. `channel`: взяти один канал (0 лівий, 1 правий) замість суміші.
pub fn to_pcm16k(input: &Path, channel: Option<u32>, cancel: &AtomicBool) -> Result<Vec<f32>, String> {
    use std::io::Read;
    let ffmpeg = need(Tool::Ffmpeg)?;
    let mut cmd = tools::command(&ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-i"]).arg(input)
        .args(["-vn", "-sn", "-dn", "-map", "0:a:0"]);
    if let Some(c) = channel {
        cmd.args(["-af", &format!("pan=mono|c0=c{c}")]);
    }
    cmd.args(["-ac", "1", "-ar", "16000", "-f", "f32le", "pipe:1"]).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("ffmpeg: {e}"))?;
    let mut stdout = child.stdout.take().unwrap();
    let mut bytes = Vec::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            return Err("cancelled".into());
        }
        let n = stdout.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ffmpeg: {}", err.lines().last().unwrap_or("conversion failed")));
    }
    Ok(bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

/// Конвертує файл у мовленнєвий Opus. `segment_s` > 0 ріже на частини такої тривалості.
/// Повертає шляхи частин по порядку.
pub fn to_speech(input: &Path, out_dir: &Path, segment_s: u32, total_s: f64, cancel: &AtomicBool, progress: Progress)
                 -> Result<Vec<PathBuf>, String> {
    let ffmpeg = need(Tool::Ffmpeg)?;
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let mut cmd = tools::command(&ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-i"]).arg(input)
        .args(["-vn", "-sn", "-dn", "-map", "0:a:0", "-ac", "1", "-ar", "16000", "-c:a", "libopus", "-b:a", SPEECH_BITRATE,
               "-application", "voip", "-progress", "pipe:1", "-nostats"]);
    let pattern = if segment_s > 0 {
        cmd.args(["-f", "segment", "-segment_time", &segment_s.to_string(), "-reset_timestamps", "1"]);
        out_dir.join("part%03d.ogg")
    } else {
        out_dir.join("part000.ogg")
    };
    cmd.arg(&pattern).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("ffmpeg: {e}"))?;
    let stdout = child.stdout.take().unwrap();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            return Err("cancelled".into());
        }
        if let Some(v) = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms=")) {
            if let Ok(us) = v.trim().parse::<f64>() {
                if total_s > 0.0 {
                    progress(((us / 1e6) / total_s).clamp(0.0, 1.0) as f32, "");
                }
            }
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ffmpeg: {}", err.lines().last().unwrap_or("conversion failed")));
    }
    let mut parts: Vec<PathBuf> = std::fs::read_dir(out_dir).map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("part") && n.ends_with(".ogg")))
        .collect();
    parts.sort();
    if parts.is_empty() {
        return Err("ffmpeg produced no audio (no audio track?)".into());
    }
    Ok(parts)
}

/// Завантажує за URL (YouTube та ~1800 інших сайтів, що підтримує yt-dlp) лише звукову доріжку
/// (найкраще аудіо без відео; якщо його немає, найменший файл зі звуком) або, для озвучки, відео до 720p.
pub fn download(url: &str, dir: &Path, video: bool, cancel: &AtomicBool, progress: Progress) -> Result<(PathBuf, MediaInfo), String> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("URL must start with http:// or https://".into());
    }
    let yt = need(Tool::YtDlp)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut cmd = tools::command(&yt);
    cmd.args(["--no-playlist", "--no-warnings", "--newline", "--no-part", "--restrict-filenames"]);
    if video {
        // для озвучки: відео до 720p (менший файл, відео не перекодовується) + найкращий звук
        cmd.args(["-f", "bv*[height<=720]+ba/b[height<=720]/b", "--merge-output-format", "mkv"]);
    } else {
        cmd.args(["-f", "ba/wa*/w", "-S", "+size,+br"]);
    }
    cmd.args([
              "--progress-template", "download:[strila] %(progress._percent_str)s %(progress._speed_str)s %(progress._eta_str)s",
              "--print", "after_move:[strilajson] %()j",
              "-o", "%(id)s.%(ext)s", "-P"]).arg(dir);
    if let Some(ff) = tools::find(Tool::Ffmpeg) {
        if let Some(d) = ff.parent() {
            cmd.arg("--ffmpeg-location").arg(d);
        }
    }
    cmd.arg("--").arg(url).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("yt-dlp: {e}"))?;
    let stdout = child.stdout.take().unwrap();
    let mut info: Option<YtInfo> = None;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            return Err("cancelled".into());
        }
        if let Some(rest) = line.strip_prefix("[strilajson] ") {
            info = serde_json::from_str(rest).ok();
        } else if let Some(rest) = line.strip_prefix("[strila] ") {
            let pct = rest.split_whitespace().next().unwrap_or("").trim_end_matches('%').parse::<f32>().unwrap_or(0.0);
            progress((pct / 100.0).clamp(0.0, 1.0), rest.trim());
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = err.lines().rev().find(|l| l.contains("ERROR")).or_else(|| err.lines().last()).unwrap_or("download failed");
        return Err(format!("yt-dlp: {}", msg.trim()));
    }
    let info = info.ok_or("yt-dlp: no file information")?;
    let path = info.filepath.clone().or(info.filename.clone()).map(PathBuf::from).ok_or("yt-dlp: no output file")?;
    if !path.is_file() {
        return Err(format!("yt-dlp: file not found: {}", path.display()));
    }
    let mi = MediaInfo {
        title: info.title,
        description: info.description.unwrap_or_default().chars().take(4000).collect(),
        uploader: info.uploader.or(info.channel).unwrap_or_default(),
        url: info.webpage_url.unwrap_or_else(|| url.to_string()),
        duration_s: info.duration.unwrap_or(0.0),
    };
    Ok((path, mi))
}

/// MIME для частин, які створює `to_speech`.
pub const SPEECH_MIME: &str = "audio/ogg";

#[cfg(test)]
mod tests {
    use super::*;

    /// Потребує ffmpeg у PATH: генерує 70 с тону і ріже по 30 с.
    #[test]
    fn converts_and_segments() {
        let Some(ff) = tools::find(Tool::Ffmpeg) else { return };
        if tools::find(Tool::Ffprobe).is_none() { return; }
        let dir = std::env::temp_dir().join(format!("strila-media-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.mp4");
        let st = tools::command(&ff).args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "sine=f=440:d=70",
            "-f", "lavfi", "-i", "color=c=black:s=320x240:d=70", "-shortest", "-y"]).arg(&src).status().unwrap();
        assert!(st.success());
        let d = duration(&src).unwrap();
        assert!((d - 70.0).abs() < 1.0, "{d}");
        let cancel = AtomicBool::new(false);
        let last = std::sync::Mutex::new(0.0f32);
        let parts = to_speech(&src, &dir.join("out"), 30, d, &cancel, &|p, _| *last.lock().unwrap() = p).unwrap();
        assert_eq!(parts.len(), 3, "{parts:?}");
        let total: f64 = parts.iter().map(|p| duration(p).unwrap()).sum();
        assert!((total - 70.0).abs() < 1.5, "{total}");
        let size: u64 = parts.iter().map(|p| std::fs::metadata(p).unwrap().len()).sum();
        assert!(size < 400_000, "{size}");
        assert!(*last.lock().unwrap() > 0.9);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
