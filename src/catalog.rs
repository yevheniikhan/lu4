//! Каталог моделей, що оновлюється без нової версії програми.
//!
//! Джерела, від найнадійнішого:
//! 1. вбудований `catalog/models.json` (на час збирання);
//! 2. той самий файл з гілки `main` репозиторію (ціни, рекомендовані моделі сценаріїв, голоси,
//!    заміни виведених моделей); приймається лише новіший за вбудований і лише як дані;
//! 3. перелік моделей самого Gemini API (`GET /v1beta/models`, ключ у заголовку): нові моделі, яких ще
//!    немає в каталозі, одразу з'являються у виборі (позначені «нова», ціна невідома).
//!
//! Усе кешується в `models_catalog.json` у теці даних; оновлення раз на добу у фоні або кнопкою.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

pub const REMOTE_URL: &str = "https://raw.githubusercontent.com/yevheniikhan/strila/main/catalog/models.json";
const BUILTIN: &str = include_str!("../catalog/models.json");
const MAX_BYTES: u64 = 256 * 1024;
const STALE_HOURS: i64 = 24;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Price {
    #[serde(rename = "in")]
    pub input: f64,
    pub out: f64,
    /// ціна діє до цієї дати включно (YYYY-MM-DD); далі наступний запис
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Model {
    pub id: String,
    /// text, tts, transcribe, live_transcribe, live_translate
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub price: Vec<Price>,
    /// USD за хвилину аудіо (розпізнавання)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
}

/// Моделі етапів сценарію.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PresetModels {
    #[serde(default)]
    pub asr: String,
    #[serde(default)]
    pub glossary: String,
    #[serde(default)]
    pub proofread: String,
    #[serde(default)]
    pub translate: String,
    #[serde(default)]
    pub voices: String,
    #[serde(default)]
    pub tts: String,
    #[serde(default)]
    pub llm: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LocalModels {
    #[serde(default)]
    pub llm: Vec<String>,
    #[serde(default)]
    pub tts: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub schema: u32,
    pub updated: String,
    #[serde(default)]
    pub models: Vec<Model>,
    #[serde(default)]
    pub presets: BTreeMap<String, PresetModels>,
    #[serde(default)]
    pub voices: Vec<String>,
    #[serde(default)]
    pub local: LocalModels,
}

/// Модель, знайдена в Gemini API, якої ще немає в каталозі.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Found {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Cache {
    catalog: Option<Catalog>,
    /// коли востаннє перевіряли віддалений каталог (RFC 3339)
    #[serde(default)]
    remote_checked: String,
    #[serde(default)]
    found: Vec<Found>,
    #[serde(default)]
    api_checked: String,
}

struct State {
    cat: Catalog,
    /// «вбудований» або «оновлений»
    remote: bool,
    cache: Cache,
}

fn safe_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:/-".contains(c))
}

/// Перевірка каталогу: лише очікувані дані розумного розміру.
pub fn validate(c: &Catalog) -> Result<(), String> {
    if c.schema != 1 {
        return Err(format!("schema {}", c.schema));
    }
    if c.models.len() > 500 || c.voices.len() > 200 || c.updated.len() != 10 {
        return Err("size".into());
    }
    for m in &c.models {
        if !safe_id(&m.id) || !matches!(m.kind.as_str(), "text" | "tts" | "transcribe" | "live_transcribe" | "live_translate" | "live_duplex") {
            return Err(format!("model {}", m.id));
        }
        if m.label.len() > 80 || m.replacement.as_deref().is_some_and(|r| !safe_id(r)) {
            return Err(format!("model {}", m.id));
        }
        let ok = |x: f64| x.is_finite() && (0.0..=1000.0).contains(&x);
        if m.price.iter().any(|p| !ok(p.input) || !ok(p.out) || p.until.as_deref().is_some_and(|u| u.len() != 10)) || m.per_min.is_some_and(|x| !ok(x)) {
            return Err(format!("price {}", m.id));
        }
    }
    for p in c.presets.values() {
        for v in [&p.asr, &p.glossary, &p.proofread, &p.translate, &p.voices, &p.tts, &p.llm] {
            if !v.is_empty() && !safe_id(v) {
                return Err(format!("preset {v}"));
            }
        }
    }
    if c.voices.iter().any(|v| v.is_empty() || v.len() > 40 || !v.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')) {
        return Err("voices".into());
    }
    if c.local.llm.iter().chain(&c.local.tts).any(|v| !safe_id(v)) {
        return Err("local".into());
    }
    Ok(())
}

pub fn builtin() -> Catalog {
    serde_json::from_str(BUILTIN).expect("catalog/models.json")
}

fn cache_path() -> std::path::PathBuf {
    crate::config::data_dir().join("models_catalog.json")
}

fn state() -> &'static RwLock<State> {
    static S: OnceLock<RwLock<State>> = OnceLock::new();
    S.get_or_init(|| {
        let base = builtin();
        let cache: Cache = std::fs::read_to_string(cache_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let (cat, remote) = match cache.catalog.clone().filter(|c| validate(c).is_ok() && c.updated > base.updated) {
            Some(c) => (c, true),
            None => (base, false),
        };
        RwLock::new(State { cat, remote, cache })
    })
}

fn save(st: &State) {
    let _ = std::fs::create_dir_all(crate::config::data_dir());
    let _ = std::fs::write(cache_path(), serde_json::to_string_pretty(&st.cache).unwrap_or_default());
}

pub fn current() -> Catalog {
    state().read().unwrap().cat.clone()
}

/// (дата каталогу, чи оновлений з мережі, скільки нових моделей з API, коли перевіряли API)
pub fn info() -> (String, bool, usize, String) {
    let s = state().read().unwrap();
    (s.cat.updated.clone(), s.remote, s.cache.found.len(), s.cache.api_checked.clone())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    /// з'явилася в API, але ще не описана в каталозі
    pub new: bool,
}

/// Моделі певного типу для вибору: каталог (без виведених) і нові з API.
pub fn list(kind: &str) -> Vec<Choice> {
    let s = state().read().unwrap();
    let mut out: Vec<Choice> = s.cat.models.iter().filter(|m| m.kind == kind && m.retired.is_none())
        .map(|m| Choice { id: m.id.clone(), label: if m.label.is_empty() { m.id.clone() } else { m.label.clone() }, new: false }).collect();
    for f in s.cache.found.iter().filter(|f| f.kind == kind) {
        if !s.cat.models.iter().any(|m| m.id == f.id) {
            out.push(Choice { id: f.id.clone(), label: if f.label.is_empty() { f.id.clone() } else { f.label.clone() }, new: true });
        }
    }
    out
}

pub fn ids(kind: &str) -> Vec<String> {
    list(kind).into_iter().map(|c| c.id).collect()
}

pub fn voices() -> Vec<String> {
    let v = state().read().unwrap().cat.voices.clone();
    if v.is_empty() { builtin().voices } else { v }
}

pub fn preset(name: &str) -> PresetModels {
    let s = state().read().unwrap();
    s.cat.presets.get(name).cloned().or_else(|| builtin().presets.get(name).cloned()).unwrap_or_default()
}

pub fn local_models() -> LocalModels {
    state().read().unwrap().cat.local.clone()
}

/// Виведена з обігу модель → заміна з каталогу.
pub fn resolve(id: &str) -> (String, Option<String>) {
    let s = state().read().unwrap();
    match s.cat.models.iter().find(|m| m.id == id && m.retired.is_some()) {
        Some(m) => match m.replacement.clone() {
            Some(r) => (r.clone(), Some(crate::i18n::tf("cat.replaced", &[&id, &r]))),
            None => (id.to_string(), Some(crate::i18n::tf("cat.retired", &[&id]))),
        },
        None => (id.to_string(), None),
    }
}

/// Ціна моделі (вхід, вихід за 1 млн токенів): зараз, після найближчої оголошеної зміни і дата зміни.
pub fn price(id: &str) -> Option<((f64, f64), (f64, f64), Option<String>)> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let s = state().read().unwrap();
    let m = s.cat.models.iter().find(|m| m.id == id)?;
    let idx = m.price.iter().position(|p| p.until.as_deref().is_none_or(|u| u >= today.as_str()))?;
    let now = &m.price[idx];
    let next = m.price.get(idx + 1).unwrap_or(now);
    let change = now.until.as_ref().filter(|_| idx + 1 < m.price.len()).map(|u| {
        chrono::NaiveDate::parse_from_str(u, "%Y-%m-%d").map(|d| (d + chrono::Duration::days(1)).format("%d.%m.%Y").to_string()).unwrap_or_default()
    });
    Some(((now.input, now.out), (next.input, next.out), change))
}

pub fn per_min(id: &str) -> Option<f64> {
    state().read().unwrap().cat.models.iter().find(|m| m.id == id).and_then(|m| m.per_min)
}

/// Тип моделі за назвою з Gemini API; None для того, що STRILA не використовує.
pub fn classify(name: &str, methods: &[String]) -> Option<&'static str> {
    let n = name.trim_start_matches("models/").to_lowercase();
    let skip = ["embedding", "imagen", "veo", "image", "banana", "aqa", "lyria", "robotics", "computer-use", "learnlm"];
    if skip.iter().any(|s| n.contains(s)) {
        return None;
    }
    if n.contains("transcribe") {
        return Some(if n.contains("live") { "live_transcribe" } else { "transcribe" });
    }
    if n.contains("tts") {
        return Some("tts");
    }
    if n.contains("duplex") {
        return Some("live_duplex");
    }
    if n.contains("live") || n.contains("native-audio") {
        return if n.contains("translate") { Some("live_translate") } else { None };
    }
    if n.starts_with("gemini") && methods.iter().any(|m| m == "generateContent") {
        return Some("text");
    }
    None
}

/// Нові моделі з відповіді `models.list`.
pub fn parse_api(v: &serde_json::Value) -> Vec<Found> {
    v["models"].as_array().cloned().unwrap_or_default().iter().filter_map(|m| {
        let name = m["name"].as_str()?;
        let methods: Vec<String> = m["supportedGenerationMethods"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let kind = classify(name, &methods)?;
        let id = name.trim_start_matches("models/").to_string();
        safe_id(&id).then(|| Found { id, kind: kind.to_string(), label: m["displayName"].as_str().unwrap_or("").chars().take(80).collect() })
    }).collect()
}

/// Оновити каталог з репозиторію. Повертає дату каталогу.
pub fn refresh_remote() -> Result<String, String> {
    let r = crate::net::agent_builder().timeout_connect(std::time::Duration::from_secs(10)).timeout_read(std::time::Duration::from_secs(20)).build()
        .get(REMOTE_URL).call().map_err(|e| e.to_string())?;
    let mut buf = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(r.into_reader(), MAX_BYTES), &mut buf).map_err(|e| e.to_string())?;
    let c: Catalog = serde_json::from_str(&buf).map_err(|e| e.to_string())?;
    validate(&c)?;
    let mut st = state().write().unwrap();
    st.cache.remote_checked = chrono::Local::now().to_rfc3339();
    if c.updated > st.cat.updated || (st.remote && c.updated >= st.cat.updated) {
        st.cat = c.clone();
        st.remote = true;
        st.cache.catalog = Some(c);
    }
    save(&st);
    Ok(st.cat.updated.clone())
}

/// Перелік моделей Gemini API для цього ключа. Повертає кількість моделей, яких немає в каталозі.
pub fn refresh_api(key: &str) -> Result<usize, String> {
    if key.trim().is_empty() {
        return Err(crate::i18n::t("trn.no_key").into());
    }
    let v: serde_json::Value = crate::net::agent().get(&format!("{}/v1beta/models?pageSize=1000", crate::genai::BASE))
        .set("x-goog-api-key", key.trim()).call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    let found = parse_api(&v);
    let mut st = state().write().unwrap();
    let known: Vec<String> = st.cat.models.iter().map(|m| m.id.clone()).collect();
    st.cache.found = found.into_iter().filter(|f| !known.contains(&f.id)).collect();
    st.cache.api_checked = chrono::Local::now().to_rfc3339();
    save(&st);
    Ok(st.cache.found.len())
}

fn stale(ts: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(ts).map(|t| (chrono::Local::now().fixed_offset() - t).num_hours() >= STALE_HOURS).unwrap_or(true)
}

/// Фонове оновлення раз на добу (каталог з репозиторію і, якщо є ключ, перелік моделей API).
pub fn refresh_if_stale(key: String) {
    let (r, a) = {
        let s = state().read().unwrap();
        (stale(&s.cache.remote_checked), stale(&s.cache.api_checked))
    };
    if !r && (!a || key.trim().is_empty()) {
        return;
    }
    std::thread::Builder::new().name("catalog".into()).spawn(move || {
        if r {
            if let Err(e) = refresh_remote() { log::info!("catalog: {e}"); }
        }
        if a && !key.trim().is_empty() {
            if let Err(e) = refresh_api(&key) { log::info!("catalog api: {e}"); }
        }
    }).ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_is_valid_and_complete() {
        let c = builtin();
        validate(&c).unwrap();
        for p in ["economy", "standard", "premium"] {
            let m = &c.presets[p];
            for id in [&m.asr, &m.glossary, &m.proofread, &m.translate, &m.voices, &m.tts] {
                let e = c.models.iter().find(|x| &x.id == id).unwrap_or_else(|| panic!("{p}: {id}"));
                assert!(e.retired.is_none(), "{id}");
            }
        }
        assert!(c.voices.len() >= 10);
        for m in c.models.iter().filter(|m| m.retired.is_some()) {
            let r = m.replacement.as_ref().unwrap();
            assert!(c.models.iter().any(|x| &x.id == r && x.retired.is_none()), "{r}");
        }
    }

    #[test]
    fn rejects_unsafe_catalog() {
        let mut c = builtin();
        c.models[0].id = "x\"; rm -rf".into();
        assert!(validate(&c).is_err());
        let mut c = builtin();
        c.models[0].price[0].input = f64::NAN;
        assert!(validate(&c).is_err());
        let mut c = builtin();
        c.schema = 2;
        assert!(validate(&c).is_err());
    }

    #[test]
    fn classifies_api_models() {
        let v = serde_json::json!({"models": [
            {"name": "models/gemini-5-flash", "displayName": "Gemini 5 Flash", "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/gemini-4-flash-tts", "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/gemini-transcribe-2", "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/gemini-transcribe-live-2", "supportedGenerationMethods": ["bidiGenerateContent"]},
            {"name": "models/gemini-5-live-translate", "supportedGenerationMethods": ["bidiGenerateContent"]},
            {"name": "models/gemini-embedding-2", "supportedGenerationMethods": ["embedContent"]},
            {"name": "models/gemini-4-native-audio", "supportedGenerationMethods": ["bidiGenerateContent"]},
            {"name": "models/gemini-live-duplex-2", "supportedGenerationMethods": ["bidiGenerateContent"]}
        ]});
        let f = parse_api(&v);
        let kinds: Vec<(&str, &str)> = f.iter().map(|x| (x.id.as_str(), x.kind.as_str())).collect();
        assert_eq!(kinds, vec![("gemini-5-flash", "text"), ("gemini-4-flash-tts", "tts"), ("gemini-transcribe-2", "transcribe"),
                               ("gemini-transcribe-live-2", "live_transcribe"), ("gemini-5-live-translate", "live_translate"),
                               ("gemini-live-duplex-2", "live_duplex")]);
        assert_eq!(f[0].label, "Gemini 5 Flash");
    }

    #[test]
    fn prices_and_replacements() {
        let (now, _, _) = price("gemini-4-carbon").unwrap();
        assert_eq!(now, (4.0, 20.0));
        assert!(price("unknown-model").is_none());
        let (r, note) = resolve("gemini-2.5-pro");
        assert_eq!(r, "gemini-3.8-flash");
        assert!(note.is_some());
        assert_eq!(resolve("gemini-4-carbon").0, "gemini-4-carbon");
        assert!(list("text").iter().all(|c| c.id != "gemini-2.5-pro"));
        assert_eq!(per_min("gemini-transcribe-1"), Some(0.005));
    }
}
