//! Зовнішні інструменти для роботи з медіа: ffmpeg (конвертування, нарізка) і yt-dlp (завантаження за URL).
//! Шукаються в теці інструментів STRILA, потім у PATH. На Windows їх можна завантажити з офіційних
//! релізів на GitHub із перевіркою SHA-256 (кнопка в інтерфейсі; без дозволу користувача нічого не качається).

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Ffmpeg,
    Ffprobe,
    YtDlp,
}

impl Tool {
    pub fn exe(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Tool::Ffmpeg, true) => "ffmpeg.exe",
            (Tool::Ffprobe, true) => "ffprobe.exe",
            (Tool::YtDlp, true) => "yt-dlp.exe",
            (Tool::Ffmpeg, false) => "ffmpeg",
            (Tool::Ffprobe, false) => "ffprobe",
            (Tool::YtDlp, false) => "yt-dlp",
        }
    }
}

/// Тека інструментів: %LOCALAPPDATA%\STRILA\tools (Windows) або ~/.local/share/STRILA/tools.
pub fn tools_dir() -> PathBuf {
    crate::config::data_dir().join("tools")
}

/// Повний шлях до інструмента: спершу тека STRILA, потім PATH.
pub fn find(tool: Tool) -> Option<PathBuf> {
    let local = tools_dir().join(tool.exe());
    if local.is_file() {
        return Some(local);
    }
    // програма, запущена з Finder, не бачить PATH оболонки: теки Homebrew перевіряємо окремо
    if cfg!(target_os = "macos") {
        for d in ["/opt/homebrew/bin", "/usr/local/bin"] {
            let p = std::path::Path::new(d).join(tool.exe());
            if p.is_file() { return Some(p); }
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(tool.exe())).find(|p| p.is_file())
}

/// Команда без вікна консолі на Windows.
pub fn command(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    // ключі API не потрібні жодному зовнішньому інструменту
    for v in crate::secrets::KEY_ENV_VARS {
        c.env_remove(v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Версія інструмента (перший рядок виводу) або None.
pub fn version(tool: Tool) -> Option<String> {
    let exe = find(tool)?;
    let arg = if tool == Tool::YtDlp { "--version" } else { "-version" };
    let out = command(&exe).arg(arg).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.lines().next().map(|l| l.trim().chars().take(80).collect())
}

const YTDLP_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const FFMPEG_BASE: &str = "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest";
const FFMPEG_WIN_ZIP: &str = "ffmpeg-master-latest-win64-gpl.zip";

fn agent() -> ureq::Agent {
    crate::net::agent_builder()
        .timeout_connect(std::time::Duration::from_secs(20))
        .timeout_read(std::time::Duration::from_secs(120))
        .build()
}

fn get_bytes(url: &str, progress: &dyn Fn(u64, u64)) -> Result<Vec<u8>, String> {
    let r = agent().get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let total: u64 = r.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut buf = Vec::with_capacity(total as usize);
    let mut rd = r.into_reader().take(400 * 1024 * 1024);
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        let n = rd.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        progress(buf.len() as u64, total);
    }
    Ok(buf)
}

/// Знаходить контрольну суму файлу в тексті формату `<hex>  <name>`.
pub fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let h = it.next()?;
        let n = it.next()?.trim_start_matches('*');
        (n == name && h.len() == 64).then(|| h.to_lowercase())
    })
}

fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn verify(bytes: &[u8], sums_url: &str, name: &str) -> Result<(), String> {
    let sums = String::from_utf8_lossy(&get_bytes(sums_url, &|_, _| {})?).to_string();
    let want = checksum_for(&sums, name).ok_or_else(|| format!("no checksum for {name}"))?;
    let got = sha256_hex(bytes);
    if got != want {
        return Err(format!("SHA-256 mismatch for {name}"));
    }
    Ok(())
}

/// Завантажує yt-dlp з офіційного релізу й перевіряє SHA-256.
pub fn install_ytdlp(progress: &dyn Fn(u64, u64)) -> Result<PathBuf, String> {
    let name = if cfg!(windows) { "yt-dlp.exe" } else if cfg!(target_os = "macos") { "yt-dlp_macos" } else { "yt-dlp_linux" };
    let bytes = get_bytes(&format!("{YTDLP_BASE}/{name}"), progress)?;
    verify(&bytes, &format!("{YTDLP_BASE}/SHA2-256SUMS"), name)?;
    let dir = tools_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dst = dir.join(Tool::YtDlp.exe());
    std::fs::write(&dst, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755));
    }
    Ok(dst)
}

/// Завантажує ffmpeg і ffprobe (Windows, збірка BtbN) і перевіряє SHA-256.
/// На інших системах ffmpeg ставиться пакетним менеджером.
pub fn install_ffmpeg(progress: &dyn Fn(u64, u64)) -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Err(if cfg!(target_os = "macos") { "install ffmpeg with Homebrew: brew install ffmpeg" } else { "install ffmpeg with your package manager (e.g. apt install ffmpeg)" }.into());
    }
    let bytes = get_bytes(&format!("{FFMPEG_BASE}/{FFMPEG_WIN_ZIP}"), progress)?;
    verify(&bytes, &format!("{FFMPEG_BASE}/checksums.sha256"), FFMPEG_WIN_ZIP)?;
    let dir = tools_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut found = 0;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().map_err(|e| e.to_string())?.replace('\\', "/");
        let file = name.rsplit('/').next().unwrap_or("").to_string();
        if name.contains("/bin/") && (file == "ffmpeg.exe" || file == "ffprobe.exe") {
            let mut out = std::fs::File::create(dir.join(&file)).map_err(|e| e.to_string())?;
            std::io::copy(&mut f, &mut out).map_err(|e| e.to_string())?;
            found += 1;
        }
    }
    if found < 2 {
        return Err("ffmpeg.exe / ffprobe.exe not found in the archive".into());
    }
    Ok(dir.join(Tool::Ffmpeg.exe()))
}

/// Оновлення yt-dlp його ж засобами (сайти часто змінюються).
pub fn update_ytdlp() -> Result<String, String> {
    let exe = find(Tool::YtDlp).ok_or("yt-dlp not found")?;
    let out = command(&exe).arg("-U").output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    Ok(text.lines().last().unwrap_or("").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_checksums() {
        let s = "aaaa  other\n0123456789abcdef0123456789abcdef0123456789abcdef0123456789ABCDEF  yt-dlp.exe\n";
        assert_eq!(checksum_for(s, "yt-dlp.exe").unwrap(), "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
        assert!(checksum_for(s, "yt-dlp").is_none());
        let bin = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *ffmpeg.zip";
        assert!(checksum_for(bin, "ffmpeg.zip").is_some());
    }

    #[test]
    fn hashes() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
