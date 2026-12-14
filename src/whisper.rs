//! Локальне розпізнавання мовлення моделями Whisper (whisper.cpp) і керування моделями:
//! перелік з Hugging Face (ggerganov/whisper.cpp), завантаження з перевіркою SHA-256, оновлення, видалення.
//!
//! Перелік береться з API репозиторію під час кожної перевірки, тож нові файли, що там з'являються,
//! видно без оновлення STRILA. Біля кожної моделі зберігається `<файл>.sha256`; якщо в репозиторії
//! вміст файлу змінився (інший SHA-256), модель позначається як така, що має оновлення.

use crate::transcribe::Segment;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub const AVAILABLE: bool = cfg!(feature = "whisper");
const REPO: &str = "ggerganov/whisper.cpp";
/// Типова модель: найновіша Whisper large-v3-turbo, 8-бітна (близько 834 MiB), точність як у повної.
pub const DEFAULT_MODEL: &str = "large-v3-turbo-q8_0";

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// коротка назва: large-v3-turbo-q8_0
    pub name: String,
    /// файл у репозиторії: ggml-large-v3-turbo-q8_0.bin
    pub file: String,
    pub size: u64,
    /// SHA-256 з репозиторію (LFS oid); порожній, якщо перелік не з мережі
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Local {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

pub fn models_dir() -> PathBuf {
    crate::config::data_dir().join("models").join("whisper")
}

pub fn model_path(name: &str) -> PathBuf {
    models_dir().join(format!("ggml-{name}.bin"))
}

fn sidecar(name: &str) -> PathBuf {
    models_dir().join(format!("ggml-{name}.bin.sha256"))
}

/// Відомі багатомовні моделі на випадок, коли перелік з мережі недоступний (розміри приблизні).
pub fn fallback_catalog() -> Vec<Model> {
    [("large-v3-turbo-q8_0", 874_188_075u64), ("large-v3-turbo-q5_0", 574_041_195), ("large-v3-turbo", 1_624_555_275),
     ("large-v3", 3_095_033_483), ("medium", 1_533_763_059), ("small", 487_601_967), ("base", 147_951_465)]
        .iter()
        .map(|(n, s)| Model { name: n.to_string(), file: format!("ggml-{n}.bin"), size: *s, sha256: String::new() })
        .collect()
}

#[derive(Deserialize)]
struct TreeEntry {
    #[serde(rename = "type")]
    kind: String,
    path: String,
    #[serde(default)]
    size: u64,
    lfs: Option<Lfs>,
}

#[derive(Deserialize)]
struct Lfs {
    oid: String,
    size: u64,
}

/// Розбирає відповідь API дерева репозиторію: лишає багатомовні ggml-моделі, без англомовних `.en`,
/// без моделей для тестів і допоміжних файлів (encoder, CoreML).
pub fn parse_tree(json: &str) -> Result<Vec<Model>, String> {
    let entries: Vec<TreeEntry> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut out: Vec<Model> = entries
        .into_iter()
        .filter(|e| e.kind == "file" && e.path.starts_with("ggml-") && e.path.ends_with(".bin"))
        .filter_map(|e| {
            let name = e.path.trim_start_matches("ggml-").trim_end_matches(".bin").to_string();
            let skip = name.contains(".en") || name.contains("encoder") || name.starts_with("tiny") || name.contains("test");
            if skip {
                return None;
            }
            let (size, sha256) = match e.lfs {
                Some(l) => (l.size, l.oid.to_lowercase()),
                None => (e.size, String::new()),
            };
            Some(Model { name, file: e.path, size, sha256 })
        })
        .collect();
    out.sort_by(|a, b| rank(&a.name).cmp(&rank(&b.name)).then(a.name.cmp(&b.name)));
    Ok(out)
}

/// Порядок у переліку: рекомендована перша, далі новіші й більші.
fn rank(name: &str) -> u8 {
    match name {
        DEFAULT_MODEL => 0,
        n if n.starts_with("large-v3-turbo") => 1,
        n if n.starts_with("large-v3") => 2,
        n if n.starts_with("large") => 3,
        n if n.starts_with("medium") => 4,
        n if n.starts_with("small") => 5,
        _ => 6,
    }
}

/// Перелік моделей з Hugging Face.
pub fn catalog() -> Result<Vec<Model>, String> {
    let url = format!("https://huggingface.co/api/models/{REPO}/tree/main");
    let body = crate::net::agent().get(&url).call().map_err(|e| format!("{url}: {e}"))?
        .into_string().map_err(|e| e.to_string())?;
    parse_tree(&body)
}

/// Встановлені моделі (файли в теці моделей).
pub fn installed() -> Vec<Local> {
    let mut v: Vec<Local> = std::fs::read_dir(models_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let f = e.file_name().to_string_lossy().to_string();
            if !(f.starts_with("ggml-") && f.ends_with(".bin")) {
                return None;
            }
            let name = f.trim_start_matches("ggml-").trim_end_matches(".bin").to_string();
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            let sha256 = std::fs::read_to_string(sidecar(&name)).unwrap_or_default().trim().to_string();
            Some(Local { name, size, sha256 })
        })
        .collect();
    v.sort_by(|a, b| rank(&a.name).cmp(&rank(&b.name)).then(a.name.cmp(&b.name)));
    v
}

/// Чи має встановлена модель новішу версію в репозиторії.
pub fn has_update(local: &Local, remote: &Model) -> bool {
    !remote.sha256.is_empty() && !local.sha256.is_empty() && local.sha256 != remote.sha256
}

/// Завантажує модель у тимчасовий файл, перевіряє SHA-256 і лише тоді замінює наявну.
pub fn download(m: &Model, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<PathBuf, String> {
    let dir = models_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let url = format!("https://huggingface.co/{REPO}/resolve/main/{}", m.file);
    let r = crate::net::agent_builder()
        .timeout_connect(std::time::Duration::from_secs(20))
        .timeout_read(std::time::Duration::from_secs(120))
        .build()
        .get(&url).call().map_err(|e| format!("{url}: {e}"))?;
    let total: u64 = r.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(m.size);
    let part = dir.join(format!("{}.part", m.file));
    let mut out = std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| e.to_string())?);
    let mut rd = r.into_reader();
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut got = 0u64;
    let result = (|| {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::i18n::t("trn.cancelled").to_string());
            }
            let n = rd.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            got += n as u64;
            progress(got, total);
        }
        out.flush().map_err(|e| e.to_string())?;
        Ok(())
    })();
    drop(out);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    let sha: String = hasher.finalize().iter().map(|x| format!("{x:02x}")).collect();
    if !m.sha256.is_empty() && sha != m.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(format!("SHA-256 mismatch for {}", m.file));
    }
    let dst = model_path(&m.name);
    std::fs::rename(&part, &dst).map_err(|e| e.to_string())?;
    let _ = std::fs::write(sidecar(&m.name), &sha);
    Ok(dst)
}

pub fn delete(name: &str) -> Result<(), String> {
    let _ = std::fs::remove_file(sidecar(name));
    std::fs::remove_file(model_path(name)).map_err(|e| e.to_string())
}

/// Видаляє всі моделі Whisper і недозавантажені файли.
pub fn delete_all() -> Result<u64, String> {
    let dir = models_dir();
    let freed = dir_size(&dir);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(freed)
}

pub fn dir_size(p: &std::path::Path) -> u64 {
    std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Завантажена модель Whisper: для запису наради модель вантажиться один раз і розпізнає частини по черзі.
#[cfg(feature = "whisper")]
pub struct Session {
    ctx: whisper_rs::WhisperContext,
}

#[cfg(feature = "whisper")]
impl Session {
    pub fn load(model: &std::path::Path) -> Result<Self, String> {
        let ctx = whisper_rs::WhisperContext::new_with_params(model, whisper_rs::WhisperContextParameters::default())
            .map_err(|e| format!("Whisper: {e}"))?;
        Ok(Self { ctx })
    }

    /// Розпізнає 16 кГц моно-сигнал. `lang`: код мови («uk», «en») або None для автовизначення.
    /// Повертає сегменти з часом від початку сигналу (секунди) і код мови.
    pub fn run(&self, pcm: &[f32], lang: Option<&str>, prompt: &str, fast: bool,
               progress: &(dyn Fn(f32) + Sync), cancel: &AtomicBool) -> Result<(Vec<Segment>, String), String> {
        use whisper_rs::{FullParams, SamplingStrategy};
        let mut state = self.ctx.create_state().map_err(|e| format!("Whisper: {e}"))?;
        // для живого запису жадібне декодування: удвічі-втричі швидше за пошук променем
        let mut params = if fast {
            FullParams::new(SamplingStrategy::Greedy { best_of: 1 })
        } else {
            FullParams::new(SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 })
        };
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16) as i32;
        params.set_n_threads(threads);
        params.set_language(Some(lang.unwrap_or("auto")));
        params.set_translate(false);
        params.set_no_context(fast);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        if !prompt.trim().is_empty() {
            params.set_initial_prompt(prompt);
        }
        // whisper.cpp викликає зворотні виклики зі свого потоку під час `full`; посилання живі до її завершення
        let prog: &'static (dyn Fn(f32) + Sync) = unsafe { std::mem::transmute(progress) };
        params.set_progress_callback_safe(move |p: i32| prog(p as f32 / 100.0));
        let cancel_ptr = cancel as *const AtomicBool as usize;
        params.set_abort_callback_safe(move || unsafe { (*(cancel_ptr as *const AtomicBool)).load(Ordering::Relaxed) });
        state.full(params, pcm).map_err(|e| {
            if cancel.load(Ordering::Relaxed) { crate::i18n::t("trn.cancelled").to_string() } else { format!("Whisper: {e}") }
        })?;
        let code = whisper_rs::get_lang_str(state.full_lang_id_from_state()).unwrap_or("").to_string();
        let mut segs = Vec::new();
        for s in state.as_iter() {
            let text = s.to_str_lossy().map(|t| t.trim().to_string()).unwrap_or_default();
            if text.is_empty() || text.starts_with('[') && text.ends_with(']') || text.starts_with('(') && text.ends_with(')') {
                continue; // [MUSIC], [BLANK_AUDIO], (музика) тощо
            }
            segs.push(Segment { start: s.start_timestamp() as f64 / 100.0, end: s.end_timestamp() as f64 / 100.0,
                                speaker: String::new(), text });
        }
        Ok((segs, code))
    }
}

#[cfg(not(feature = "whisper"))]
pub struct Session;

#[cfg(not(feature = "whisper"))]
impl Session {
    pub fn load(_: &std::path::Path) -> Result<Self, String> {
        Err(crate::i18n::t("whisper.unavailable").into())
    }
    pub fn run(&self, _: &[f32], _: Option<&str>, _: &str, _: bool, _: &(dyn Fn(f32) + Sync), _: &AtomicBool)
               -> Result<(Vec<Segment>, String), String> {
        Err(crate::i18n::t("whisper.unavailable").into())
    }
}

/// Розпізнає увесь сигнал (завантажує модель на один раз).
pub fn transcribe(model: &std::path::Path, pcm: &[f32], lang: Option<&str>, prompt: &str,
                  progress: &(dyn Fn(f32) + Sync), cancel: &AtomicBool) -> Result<(Vec<Segment>, String), String> {
    Session::load(model)?.run(pcm, lang, prompt, false, progress, cancel)
}

/// Зводить репліки двох каналів (співрозмовники й я) в один хронологічний транскрипт.
pub fn merge_channels(mut others: Vec<Segment>, mut me: Vec<Segment>, other_label: &str, me_label: &str) -> Vec<Segment> {
    for s in &mut others { s.speaker = other_label.to_string(); }
    for s in &mut me { s.speaker = me_label.to_string(); }
    let mut all: Vec<Segment> = others.into_iter().chain(me).collect();
    all.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_keeps_multilingual_models_recommended_first() {
        let json = r#"[
          {"type":"file","path":"README.md","size":10},
          {"type":"file","path":"ggml-base.bin","size":134,"lfs":{"oid":"AA","size":147951465}},
          {"type":"file","path":"ggml-base.en.bin","size":134,"lfs":{"oid":"bb","size":147964211}},
          {"type":"file","path":"ggml-tiny.bin","size":134,"lfs":{"oid":"cc","size":77691713}},
          {"type":"file","path":"ggml-large-v3-turbo.bin","size":134,"lfs":{"oid":"dd","size":1624555275}},
          {"type":"file","path":"ggml-large-v3-turbo-q8_0.bin","size":134,"lfs":{"oid":"ee","size":874188075}},
          {"type":"file","path":"ggml-large-v3-encoder.mlmodelc.zip","size":134},
          {"type":"directory","path":"models"}
        ]"#;
        let m = parse_tree(json).unwrap();
        let names: Vec<&str> = m.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["large-v3-turbo-q8_0", "large-v3-turbo", "base"]);
        assert_eq!(m[2].sha256, "aa");
        assert_eq!(m[0].size, 874188075);
    }

    #[test]
    fn update_only_when_both_hashes_known_and_differ() {
        let l = Local { name: "base".into(), size: 1, sha256: "aa".into() };
        let mut r = Model { name: "base".into(), file: "ggml-base.bin".into(), size: 1, sha256: "aa".into() };
        assert!(!has_update(&l, &r));
        r.sha256 = "bb".into();
        assert!(has_update(&l, &r));
        r.sha256.clear();
        assert!(!has_update(&l, &r));
    }

    #[test]
    fn channels_merge_in_time_order_with_labels() {
        let s = |a: f64, t: &str| Segment { start: a, end: a + 1.0, speaker: String::new(), text: t.into() };
        let m = merge_channels(vec![s(0.0, "hello"), s(5.0, "bye")], vec![s(2.0, "привіт")], "Others", "Me");
        let v: Vec<(&str, &str)> = m.iter().map(|x| (x.speaker.as_str(), x.text.as_str())).collect();
        assert_eq!(v, [("Others", "hello"), ("Me", "привіт"), ("Others", "bye")]);
    }
}

/// Перевірка на справжній моделі: STRILA_WHISPER_MODEL=/шлях/ggml-*.bin STRILA_WHISPER_WAV=/шлях/16k.wav cargo test whisper_live -- --ignored
#[cfg(all(test, feature = "whisper"))]
mod live {
    #[test]
    #[ignore]
    fn whisper_live() {
        let (Ok(m), Ok(w)) = (std::env::var("STRILA_WHISPER_MODEL"), std::env::var("STRILA_WHISPER_WAV")) else { return };
        let mut r = hound::WavReader::open(w).unwrap();
        let pcm: Vec<f32> = r.samples::<i16>().map(|s| s.unwrap() as f32 / 32768.0).collect();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let res = super::transcribe(std::path::Path::new(&m), &pcm, None, "", &|_| {}, &cancel);
        println!("{res:?}");
    }
}
