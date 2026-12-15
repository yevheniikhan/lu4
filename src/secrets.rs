//! Ключі API. Порядок зберігання:
//! 1. Windows Credential Manager (keyring), прив'язаний до облікового запису Windows;
//! 2. якщо сховище недоступне: файл `secrets.json`, де значення зашифровані DPAPI (Windows,
//!    розшифрувати може лише той самий користувач на тому самому комп'ютері);
//! 3. змінні середовища `GEMINI_API_KEY` / `GOOGLE_API_KEY` (лише читання).
//!
//! Режим «лише на сеанс» тримає ключ у пам'яті й прибирає збережені копії.
//! Старі незашифровані записи файлу переносяться в сховище Windows або шифруються під час читання.
//! Усі відомі ключі реєструються в журналі для маскування.
use crate::config::{app_dir, APP_NAME};
use std::collections::HashMap;
use std::sync::Mutex;

pub const GEMINI_KEY: &str = "gemini_api_key";
pub const VERTEX_KEY: &str = "vertex_api_key";

/// Змінні середовища з ключами: не передаються дочірнім процесам (yt-dlp, ffmpeg, локальні сервери).
pub const KEY_ENV_VARS: &[&str] = &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GENAI_API_KEY"];

/// Де зараз лежить ключ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    None,
    /// Windows Credential Manager / системне сховище
    Keyring,
    /// файл, значення зашифроване DPAPI
    Encrypted,
    /// файл без шифрування (не Windows, права лише для власника)
    PlainFile,
    Env,
    /// лише пам'ять програми до її закриття
    Session,
}

pub struct Secrets {
    cache: Mutex<HashMap<String, String>>,
    stores: Mutex<HashMap<String, Store>>,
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

fn write_file(m: &HashMap<String, String>) {
    let p = file_path();
    if m.is_empty() {
        let _ = std::fs::remove_file(&p);
        return;
    }
    if std::fs::write(&p, serde_json::to_string(m).unwrap_or_default()).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
        }
    }
}

const ENC_PREFIX: &str = "dpapi:";

/// Шифрування DPAPI (область поточного користувача). Поза Windows недоступне.
mod protect {
    #[allow(dead_code)]
    #[cfg(windows)]
    pub fn available() -> bool {
        true
    }
    #[allow(dead_code)]
    #[cfg(not(windows))]
    pub fn available() -> bool {
        false
    }

    #[cfg(windows)]
    fn call(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let ok = unsafe {
            if encrypt {
                CryptProtectData(&input, windows::core::PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_ok()
            } else {
                CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_ok()
            }
        };
        if !ok || out.pbData.is_null() {
            return None;
        }
        let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
        }
        Some(v)
    }

    #[cfg(windows)]
    pub fn encrypt(data: &[u8]) -> Option<Vec<u8>> {
        call(data, true)
    }
    #[cfg(windows)]
    pub fn decrypt(data: &[u8]) -> Option<Vec<u8>> {
        call(data, false)
    }
    #[cfg(not(windows))]
    pub fn encrypt(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
    #[cfg(not(windows))]
    pub fn decrypt(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

fn seal(value: &str) -> Option<String> {
    use base64::Engine as _;
    protect::encrypt(value.as_bytes()).map(|c| format!("{ENC_PREFIX}{}", base64::engine::general_purpose::STANDARD.encode(c)))
}

fn unseal(stored: &str) -> Option<String> {
    use base64::Engine as _;
    let b = base64::engine::general_purpose::STANDARD.decode(stored.strip_prefix(ENC_PREFIX)?).ok()?;
    protect::decrypt(&b).and_then(|v| String::from_utf8(v).ok())
}

fn keyring_get(service: &str, name: &str) -> Option<String> {
    keyring::Entry::new(service, name).ok().and_then(|e| e.get_password().ok()).filter(|v| !v.is_empty())
}

fn keyring_set(name: &str, value: &str) -> bool {
    keyring::Entry::new(APP_NAME, name).ok().map(|e| e.set_password(value).is_ok()).unwrap_or(false)
}

fn keyring_delete(name: &str) {
    if let Ok(e) = keyring::Entry::new(APP_NAME, name) {
        let _ = e.delete_credential();
    }
}

/// Скорочений відбиток ключа для інтерфейсу: «AIza…9xQk».
pub fn fingerprint(key: &str) -> String {
    let k = key.trim();
    let n = k.chars().count();
    if n < 12 {
        return "•".repeat(n.min(8));
    }
    let head: String = k.chars().take(4).collect();
    let tail: String = k.chars().skip(n - 4).collect();
    format!("{head}…{tail}")
}

/// Чи схоже на ключ Gemini API (AIza…, 39 символів) або ключ Agent Platform Express.
pub fn looks_like_key(key: &str) -> bool {
    let k = key.trim();
    k.len() >= 30 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// Назви служб у сховищі облікових даних, якими користувалися попередні версії.
const LEGACY_SERVICES: &[&str] = &["Uluelu", "LiveTranslatorUA"];

impl Default for Secrets {
    fn default() -> Self {
        Self::new()
    }
}

impl Secrets {
    pub fn new() -> Self {
        Self { cache: Mutex::new(HashMap::new()), stores: Mutex::new(HashMap::new()), memory_only: false }
    }

    /// Секрети, передані ззовні (хабом), живуть лише в пам'яті процесу.
    pub fn in_memory(values: HashMap<String, String>) -> Self {
        for v in values.values() {
            crate::logging::register_secret(v);
        }
        let stores = values.keys().map(|k| (k.clone(), Store::Session)).collect();
        Self { cache: Mutex::new(values), stores: Mutex::new(stores), memory_only: true }
    }

    pub fn backend_name(&self) -> &'static str {
        if cfg!(windows) { "Windows Credential Manager" } else { "keyring / file" }
    }

    /// Де лежить ключ (після першого `get`).
    pub fn store(&self, name: &str) -> Store {
        if !self.cache.lock().unwrap().contains_key(name) {
            self.get(name);
        }
        self.stores.lock().unwrap().get(name).copied().unwrap_or(Store::None)
    }

    fn remember(&self, name: &str, val: &str, store: Store) {
        crate::logging::register_secret(val);
        self.cache.lock().unwrap().insert(name.to_string(), val.to_string());
        self.stores.lock().unwrap().insert(name.to_string(), if val.is_empty() { Store::None } else { store });
    }

    pub fn get(&self, name: &str) -> String {
        if let Some(v) = self.cache.lock().unwrap().get(name) {
            return v.clone();
        }
        if self.memory_only {
            return String::new();
        }
        if let Some(v) = keyring_get(APP_NAME, name) {
            self.remember(name, &v, Store::Keyring);
            return v;
        }
        // запасний файл: зашифроване значення або старий відкритий запис (переноситься)
        let mut file = read_file();
        if let Some(stored) = file.get(name).cloned().filter(|v| !v.is_empty()) {
            if stored.starts_with(ENC_PREFIX) {
                if let Some(v) = unseal(&stored) {
                    self.remember(name, &v, Store::Encrypted);
                    return v;
                }
                log::warn!("Не вдалося розшифрувати ключ {name} (інший користувач Windows чи комп'ютер?)");
            } else {
                let store = if keyring_set(name, &stored) {
                    file.remove(name);
                    log::info!("Ключ {name} перенесено з файлу до сховища Windows");
                    Store::Keyring
                } else if let Some(enc) = seal(&stored) {
                    file.insert(name.to_string(), enc);
                    log::info!("Ключ {name} у файлі зашифровано DPAPI");
                    Store::Encrypted
                } else {
                    Store::PlainFile
                };
                write_file(&file);
                self.remember(name, &stored, store);
                return stored;
            }
        }
        // перенесення ключа з попередніх назв програми
        for legacy in LEGACY_SERVICES {
            if let Some(v) = keyring_get(legacy, name) {
                log::info!("Ключ {name} перенесено зі сховища «{legacy}»");
                let store = if keyring_set(name, &v) { Store::Keyring } else { Store::Session };
                self.remember(name, &v, store);
                return v;
            }
        }
        if let Some(v) = env_fallback(name) {
            self.remember(name, &v, Store::Env);
            return v;
        }
        self.remember(name, "", Store::None);
        String::new()
    }

    /// Зберегти ключ: сховище Windows, інакше файл (зашифрований DPAPI, де можливо).
    pub fn set(&self, name: &str, value: &str) {
        let value = value.trim().to_string();
        if self.memory_only {
            self.remember(name, &value, Store::Session);
            return;
        }
        if value.is_empty() {
            self.forget(name);
            return;
        }
        let mut file = read_file();
        let store = if keyring_set(name, &value) {
            file.remove(name);
            Store::Keyring
        } else if let Some(enc) = seal(&value) {
            file.insert(name.to_string(), enc);
            Store::Encrypted
        } else {
            file.insert(name.to_string(), value.clone());
            Store::PlainFile
        };
        write_file(&file);
        self.remember(name, &value, store);
    }

    /// Ключ лише на час роботи програми: збережені копії видаляються.
    pub fn set_session(&self, name: &str, value: &str) {
        let value = value.trim().to_string();
        if !self.memory_only {
            self.erase_persisted(name);
        }
        self.remember(name, &value, Store::Session);
    }

    fn erase_persisted(&self, name: &str) {
        keyring_delete(name);
        let mut file = read_file();
        if file.remove(name).is_some() {
            write_file(&file);
        }
    }

    /// Видалити ключ звідусіль, де його зберігала програма (змінні середовища лишаються як є).
    pub fn forget(&self, name: &str) {
        if !self.memory_only {
            self.erase_persisted(name);
        }
        self.remember(name, "", Store::None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_hides_middle() {
        let fake = format!("{}{}", "AIza", "-test-0123456789abcdefghijklmnop9xQk");
        assert_eq!(fingerprint(&fake), "AIza…9xQk");
        assert_eq!(fingerprint("short"), "•••••");
        assert!(looks_like_key(&fake));
        assert!(!looks_like_key("my key here"));
    }

    #[test]
    fn session_store_stays_in_memory() {
        let s = Secrets::in_memory(HashMap::new());
        s.set_session("x", "value-1234567890");
        assert_eq!(s.get("x"), "value-1234567890");
        assert_eq!(s.store("x"), Store::Session);
        s.forget("x");
        assert_eq!(s.get("x"), "");
        assert_eq!(s.store("x"), Store::None);
    }

    #[test]
    fn unseal_rejects_plain_text() {
        assert!(unseal("plain").is_none());
        if !protect::available() {
            assert!(seal("abc").is_none());
        }
    }
}
