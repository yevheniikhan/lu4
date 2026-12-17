//! Оновлення STRILA: перевірка випусків на GitHub, завантаження встановлювача з перевіркою SHA-256
//! і його запуск. Перевірка відбувається лише на вимогу (кнопка), без фонових запитів.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

const REPO: &str = "yevheniikhan/strila";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    pub version: String,
    pub page: String,
    pub setup_url: String,
    pub setup_name: String,
    pub sha_url: String,
}

/// Версія як (major, minor, patch, випуск без суфікса, суфікс): «0.5.1-beta» < «0.5.1» < «0.6.0-beta».
fn key(v: &str) -> (u64, u64, u64, bool, String) {
    let v = v.trim().trim_start_matches('v');
    let (num, pre) = v.split_once('-').unwrap_or((v, ""));
    let mut it = num.split('.').map(|x| x.parse::<u64>().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0), pre.is_empty(), pre.to_string())
}

pub fn is_newer(remote: &str, local: &str) -> bool {
    key(remote) > key(local)
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[derive(serde::Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(serde::Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Файл випуску для цієї системи: встановлювач для Windows, архів з STRILA.app для Mac.
const ASSET_SUFFIX: &str = if cfg!(target_os = "macos") { "-macos-arm64.zip" } else { "-windows-x64-setup.exe" };

/// Найновіший випуск із файлом для цієї системи (бета-випуски теж враховуються).
pub fn parse_releases(json: &str) -> Result<Option<Release>, String> {
    let list: Vec<GhRelease> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let best = list
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let setup = r.assets.iter().find(|a| a.name.ends_with(ASSET_SUFFIX))?;
            let sha = r.assets.iter().find(|a| a.name == format!("{}.sha256", setup.name))?;
            Some(Release {
                version: r.tag_name.trim_start_matches('v').to_string(),
                tag: r.tag_name.clone(),
                page: r.html_url.clone(),
                setup_url: setup.browser_download_url.clone(),
                setup_name: setup.name.clone(),
                sha_url: sha.browser_download_url.clone(),
            })
        })
        .max_by(|a, b| key(&a.version).cmp(&key(&b.version)));
    Ok(best)
}

pub fn latest() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=15");
    let body = crate::net::agent().get(&url).set("Accept", "application/vnd.github+json").call()
        .map_err(|e| format!("GitHub: {e}"))?.into_string().map_err(|e| e.to_string())?;
    parse_releases(&body)
}

/// Завантажує встановлювач у тимчасову теку й перевіряє SHA-256. Повертає шлях до нього.
pub fn download(r: &Release, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<PathBuf, String> {
    use sha2::{Digest, Sha256};
    let agent = crate::net::agent_builder()
        .timeout_connect(std::time::Duration::from_secs(20))
        .timeout_read(std::time::Duration::from_secs(120))
        .build();
    let sums = agent.get(&r.sha_url).call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())?;
    let want = crate::tools::checksum_for(&sums, &r.setup_name).ok_or("no checksum")?;
    let resp = agent.get(&r.setup_url).call().map_err(|e| e.to_string())?;
    let total: u64 = resp.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let dir = std::env::temp_dir().join("strila-update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(&r.setup_name);
    let mut out = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let mut rd = resp.into_reader();
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut got = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(out);
            let _ = std::fs::remove_file(&path);
            return Err(crate::i18n::t("trn.cancelled").into());
        }
        let n = rd.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        progress(got, total);
    }
    drop(out);
    let sha: String = h.finalize().iter().map(|x| format!("{x:02x}")).collect();
    if sha != want {
        let _ = std::fs::remove_file(&path);
        return Err(format!("SHA-256 mismatch for {}", r.setup_name));
    }
    Ok(path)
}

/// Запускає встановлювач (він закриє STRILA, замінить файли й запустить нову версію).
pub fn run_installer(path: &std::path::Path) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        // Mac: відкриваємо архів (Finder розпакує STRILA.app), далі перетягнути в «Програми»
        return open::that(path).map_err(|e| e.to_string());
    }
    if !cfg!(windows) {
        return Err("Windows only".into());
    }
    let mut c = std::process::Command::new(path);
    for v in crate::secrets::KEY_ENV_VARS {
        c.env_remove(v);
    }
    c.args(["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPPLICATIONS"])
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Видаляє все, що STRILA завантажувала: ffmpeg, yt-dlp, моделі Whisper і HT-Demucs.
/// Налаштування, ключі й ваші записи не чіпає. Повертає звільнене місце в байтах.
pub fn purge_downloads() -> Result<u64, String> {
    let mut freed = 0;
    let tools = crate::tools::tools_dir();
    if tools.exists() {
        freed += crate::whisper::dir_size(&tools);
        std::fs::remove_dir_all(&tools).map_err(|e| e.to_string())?;
    }
    freed += crate::whisper::delete_all()?;
    freed += crate::stems::delete_model().unwrap_or(0);
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("strila-update"));
    Ok(freed)
}

/// Скільки займає завантажене (для підпису кнопки).
pub fn downloads_size() -> u64 {
    crate::whisper::dir_size(&crate::tools::tools_dir()) + crate::whisper::dir_size(&crate::whisper::models_dir())
        + crate::stems::model_status().1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Мережева перевірка: STRILA_NET_TEST=1 cargo test update_live -- --nocapture
    #[test]
    fn update_live() {
        if std::env::var("STRILA_NET_TEST").is_err() { return; }
        println!("{:?}", latest());
    }

    #[test]
    fn versions_compare_with_prerelease() {
        assert!(is_newer("0.5.1-beta", "0.5.0-beta"));
        assert!(is_newer("v0.6.0-beta", "0.5.9"));
        assert!(is_newer("0.5.1", "0.5.1-beta"));
        assert!(!is_newer("0.5.1-beta", "0.5.1-beta"));
        assert!(!is_newer("0.4.9", "0.5.0-beta"));
    }

    #[test]
    fn picks_highest_release_with_installer_and_checksum() {
        let json = r#"[
          {"tag_name":"v0.5.0-beta","html_url":"u1","draft":false,"assets":[
            {"name":"strila-0.5.0-beta-windows-x64-setup.exe","browser_download_url":"a"},
            {"name":"strila-0.5.0-beta-windows-x64-setup.exe.sha256","browser_download_url":"b"}]},
          {"tag_name":"v0.6.0-beta","html_url":"u2","draft":true,"assets":[]},
          {"tag_name":"v0.5.1-beta","html_url":"u3","draft":false,"assets":[
            {"name":"strila-0.5.1-beta-windows-x64-setup.exe","browser_download_url":"c"},
            {"name":"strila-0.5.1-beta-windows-x64-setup.exe.sha256","browser_download_url":"d"}]},
          {"tag_name":"v0.4.1-beta","html_url":"u4","draft":false,"assets":[
            {"name":"strila-0.4.1-beta-windows-x64.zip","browser_download_url":"e"}]}
        ]"#;
        // назви файлів для системи, на якій іде тест (на Mac шукається архів з STRILA.app)
        let json = json.replace("-windows-x64-setup.exe", ASSET_SUFFIX);
        let r = parse_releases(&json).unwrap().unwrap();
        assert_eq!((r.version.as_str(), r.setup_url.as_str(), r.sha_url.as_str()), ("0.5.1-beta", "c", "d"));
    }
}
