//! Файловий лог %APPDATA%\STRILA\logs\app.log з ротацією (5 × 5 МБ) і маскуванням ключів.
use crate::config::{app_dir, APP_NAME, APP_VERSION};
use regex::Regex;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, RwLock};

static SECRETS: RwLock<Vec<String>> = RwLock::new(Vec::new());
static VERBOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn register_secret(s: &str) {
    let s = s.trim();
    if s.len() > 8 {
        let mut v = SECRETS.write().unwrap();
        if !v.iter().any(|x| x == s) {
            v.push(s.to_string());
        }
    }
}

fn patterns() -> &'static [Regex] {
    static P: OnceLock<Vec<Regex>> = OnceLock::new();
    P.get_or_init(|| {
        vec![
            Regex::new(r"AIza[0-9A-Za-z_\-]{20,}").unwrap(),
            Regex::new(r"(?i)(key=)[^&\s'\x22]+").unwrap(),
            Regex::new(r"(?i)(bearer\s+)[^\s'\x22]+").unwrap(),
            Regex::new(r#"(?i)("?(?:api_key|refresh_token|private_key|access_token|client_secret)"?\s*[:=]\s*"?)[^"\s,}]+"#).unwrap(),
        ]
    })
}

pub fn redact(text: &str) -> String {
    let mut t = text.to_string();
    for s in SECRETS.read().unwrap().iter() {
        if t.contains(s.as_str()) {
            let masked = format!("{}…{}", &s[..4.min(s.len())], &s[s.len().saturating_sub(3)..]);
            t = t.replace(s.as_str(), &masked);
        }
    }
    for (i, p) in patterns().iter().enumerate() {
        t = if i == 0 {
            p.replace_all(&t, |c: &regex::Captures| format!("{}***", &c[0][..6])).into_owned()
        } else {
            p.replace_all(&t, "${1}***").into_owned()
        };
    }
    t
}

pub fn logs_dir() -> PathBuf {
    let p = app_dir().join("logs");
    let _ = std::fs::create_dir_all(&p);
    p
}

pub fn log_file() -> PathBuf {
    logs_dir().join("app.log")
}

struct FileLogger {
    file: Mutex<Option<File>>,
}

const MAX_BYTES: u64 = 5_000_000;
const BACKUPS: usize = 5;

impl FileLogger {
    fn rotate_if_needed(&self, f: &mut Option<File>) {
        let path = log_file();
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if size < MAX_BYTES {
            return;
        }
        *f = None;
        for i in (1..BACKUPS).rev() {
            let _ = std::fs::rename(path.with_extension(format!("log.{i}")), path.with_extension(format!("log.{}", i + 1)));
        }
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
        *f = OpenOptions::new().create(true).append(true).open(&path).ok();
    }
}

impl log::Log for FileLogger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        let own = m.target().starts_with("strila");
        // у детальному режимі пишемо й повідомлення eframe про створення/видалення вікон (діагностика)
        if m.target().starts_with("eframe::native") && VERBOSE.load(std::sync::atomic::Ordering::Relaxed) {
            return m.level() <= log::Level::Debug;
        }
        if own {
            m.level() <= if VERBOSE.load(std::sync::atomic::Ordering::Relaxed) { log::Level::Debug } else { log::Level::Info }
        } else {
            m.level() <= log::Level::Warn
        }
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format!("{} {:<5} [{}] {}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"), r.level(),
                           std::thread::current().name().unwrap_or("?"), redact(&r.args().to_string()));
        let mut g = self.file.lock().unwrap();
        self.rotate_if_needed(&mut g);
        if let Some(f) = g.as_mut() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
        if cfg!(debug_assertions) {
            eprint!("{line}");
        }
    }

    fn flush(&self) {}
}

pub fn set_verbose(v: bool) {
    VERBOSE.store(v, std::sync::atomic::Ordering::Relaxed);
}

pub fn init(verbose: bool) {
    set_verbose(verbose);
    let f = OpenOptions::new().create(true).append(true).open(log_file()).ok();
    let logger = Box::leak(Box::new(FileLogger { file: Mutex::new(f) }));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Debug);
    }
    std::panic::set_hook(Box::new(|info| {
        log::error!("PANIC: {info}\n{}", std::backtrace::Backtrace::force_capture());
    }));
    log::info!("{}", "=".repeat(70));
    log::info!("{APP_NAME} {APP_VERSION} (build {}) запущено", crate::config::build_id());
    for l in environment_report() {
        log::info!("{l}");
    }
}

pub fn environment_report() -> Vec<String> {
    let mut v = vec![
        format!("{APP_NAME} {APP_VERSION}, {} {}", std::env::consts::OS, std::env::consts::ARCH),
        format!("Exe: {}", std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()),
        format!("Налаштування: {}", crate::config::Settings::path().display()),
    ];
    for var in ["GOOGLE_GENAI_USE_ENTERPRISE", "GOOGLE_GENAI_USE_VERTEXAI", "GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_LOCATION",
                "GOOGLE_APPLICATION_CREDENTIALS", "GEMINI_API_KEY", "GOOGLE_API_KEY", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY"] {
        if let Ok(val) = std::env::var(var) {
            let shown = if var.contains("KEY") || var.contains("CREDENTIALS") { "(задано, приховано)".to_string() } else { val };
            v.push(format!("ENV {var} = {shown}"));
        }
    }
    v
}

pub fn tail(n: usize) -> String {
    match std::fs::read_to_string(log_file()) {
        Ok(t) => {
            let lines: Vec<&str> = t.lines().collect();
            lines[lines.len().saturating_sub(n)..].join("\n")
        }
        Err(e) => format!("(не вдалося прочитати лог: {e})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redacts() {
        register_secret("sk-supersecretvalue123");
        let t = redact("key=AIzaSyABCDEFGHIJKLMNOPQRSTUVWXYZ012345 Bearer sk-supersecretvalue123 \"refresh_token\": \"abc\" ok");
        assert!(!t.contains("AIzaSyABCDEFGHIJ"), "{t}");
        assert!(!t.contains("supersecretvalue"), "{t}");
        assert!(!t.contains("\"abc\""), "{t}");
        assert!(t.ends_with("ok"));
    }
}
