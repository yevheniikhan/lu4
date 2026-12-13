//! Ключі API: Windows Credential Manager (keyring) або змінні середовища; запасний варіант — файл.
use crate::config::{app_dir, APP_NAME};
use std::collections::HashMap;
use std::sync::Mutex;

pub const GEMINI_KEY: &str = "gemini_api_key";
pub const VERTEX_KEY: &str = "vertex_api_key";

pub struct Secrets {
    cache: Mutex<HashMap<String, String>>,
    /// Лише пам'ять: нічого не читається з диска чи сховища ОС і нічого туди не пишеться (strila-node).
    memory_only: bool,
}

fn env_fallback(name: &str) -> Option<String> {
    let vars: &[&str] = match name {
        GEMINI_KEY => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        _ => &[],
    };
    vars.iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
}

fn file_path() -> std::path::PathBuf {
    app_dir().join("secrets.json")
}

fn read_file() -> HashMap<String, String> {
    std::fs::read_to_string(file_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Назви служб у сховищі облікових даних, якими користувалися попередні версії.
const LEGACY_SERVICES: &[&str] = &[crate::config::LEGACY_APP_DIR, "Uluelu", "LiveTranslatorUA"];

impl Secrets {
    pub fn new() -> Self {
        Self { cache: Mutex::new(HashMap::new()), memory_only: false }
    }

    /// Секрети, передані ззовні (хабом), живуть лише в пам'яті процесу.
    pub fn in_memory(values: HashMap<String, String>) -> Self {
        for v in values.values() {
            crate::logging::register_secret(v);
        }
        Self { cache: Mutex::new(values), memory_only: true }
    }

    #[allow(dead_code)]
    pub fn backend_name(&self) -> &'static str {
        if cfg!(windows) { "Windows Credential Manager" } else { "keyring / file" }
    }

    pub fn get(&self, name: &str) -> String {
        if let Some(v) = self.cache.lock().unwrap().get(name) {
            return v.clone();
        }
        if self.memory_only {
            return String::new();
        }
        let mut val = keyring::Entry::new(APP_NAME, name).ok().and_then(|e| e.get_password().ok()).unwrap_or_default();
        if val.is_empty() {
            val = read_file().get(name).cloned().unwrap_or_default();
        }
        if val.is_empty() {
            // перенесення ключа з попередніх назв програми
            for legacy in LEGACY_SERVICES {
                if let Some(v) = keyring::Entry::new(legacy, name).ok().and_then(|e| e.get_password().ok()).filter(|v| !v.is_empty()) {
                    log::info!("Ключ {name} перенесено зі сховища «{legacy}»");
                    let _ = keyring::Entry::new(APP_NAME, name).map(|e| e.set_password(&v));
                    val = v;
                    break;
                }
            }
        }
        if val.is_empty() {
            val = env_fallback(name).unwrap_or_default();
        }
        crate::logging::register_secret(&val);
        self.cache.lock().unwrap().insert(name.to_string(), val.clone());
        val
    }

    pub fn set(&self, name: &str, value: &str) {
        let value = value.trim().to_string();
        crate::logging::register_secret(&value);
        self.cache.lock().unwrap().insert(name.to_string(), value.clone());
        if self.memory_only {
            return;
        }
        let stored = keyring::Entry::new(APP_NAME, name).ok().map(|e| {
            if value.is_empty() { e.delete_credential().is_ok() } else { e.set_password(&value).is_ok() }
        }).unwrap_or(false);
        if !stored {
            let mut m = read_file();
            m.insert(name.to_string(), value);
            let _ = std::fs::write(file_path(), serde_json::to_string(&m).unwrap_or_default());
        }
    }
}
