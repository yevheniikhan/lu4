//! Фон без голосу для озвучки записів: HT-Demucs (бібліотека stem-splitter-core, ONNX Runtime) ділить звук
//! на вокал, ударні, бас і решту; фон = ударні + бас + решта. Модель (~200 МБ) завантажується з Hugging Face
//! під час першого використання й перевіряється за SHA-256; кеш лежить у теці бібліотеки.
//!
//! Функція `stems` вмикається в офіційних збірках (MSVC). Без неї `background` повертає помилку, а
//! озвучка кладеться на приглушений оригінал, як і раніше.
use crate::tools::{self, Tool};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub const AVAILABLE: bool = cfg!(feature = "stems");
/// Довжина шматка для розділення: HT-Demucs тримає весь шматок у пам'яті.
pub const PIECE_S: f64 = 600.0;
#[cfg_attr(not(feature = "stems"), allow(dead_code))]
const MODEL: &str = "htdemucs_ort_v1";

/// Межі шматків [початок, тривалість] для запису тривалістю `total_s`.
pub fn pieces(total_s: f64) -> Vec<(f64, f64)> {
    let mut v = Vec::new();
    let mut t = 0.0;
    while t < total_s - 0.05 {
        let d = PIECE_S.min(total_s - t);
        v.push((t, d));
        t += d;
    }
    if v.is_empty() {
        v.push((0.0, total_s.max(0.1)));
    }
    v
}

fn ffmpeg() -> Result<PathBuf, String> {
    tools::find(Tool::Ffmpeg).ok_or_else(|| "ffmpeg not found".to_string())
}

fn run(mut c: std::process::Command) -> Result<(), String> {
    let o = c.output().map_err(|e| e.to_string())?;
    if o.status.success() { Ok(()) } else {
        Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("ffmpeg failed").to_string())
    }
}

/// Фон без голосу для всього файлу `media`: WAV 44,1 кГц стерео у `work`.
pub fn background(media: &Path, work: &Path, progress: &dyn Fn(f32), cancel: &AtomicBool) -> Result<PathBuf, String> {
    if !AVAILABLE {
        return Err(crate::i18n::t("stems.unavailable").into());
    }
    let ff = ffmpeg()?;
    let dir = work.join("stems");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let total = crate::media::duration(media).unwrap_or(0.0);
    let parts = pieces(total);
    let mut list = String::new();
    for (i, (start, dur)) in parts.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("trn.cancelled").into());
        }
        let wav = dir.join(format!("in_{i:03}.wav"));
        let mut c = tools::command(&ff);
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-ss", &format!("{start:.3}"), "-t", &format!("{dur:.3}"), "-i"])
            .arg(media).args(["-vn", "-ac", "2", "-ar", "44100", "-c:a", "pcm_s16le"]).arg(&wav);
        run(c)?;
        let base = i as f32 / parts.len() as f32;
        let span = 1.0 / parts.len() as f32;
        let stems = split(&wav, &dir.join(format!("out_{i:03}")), &|p| progress(base + span * p))?;
        let bg = dir.join(format!("bg_{i:03}.wav"));
        let mut c = tools::command(&ff);
        c.args(["-hide_banner", "-loglevel", "error", "-y"]);
        for s in &stems {
            c.arg("-i").arg(s);
        }
        c.args(["-filter_complex", &format!("amix=inputs={}:normalize=0:duration=longest", stems.len()), "-c:a", "pcm_s16le"]).arg(&bg);
        run(c)?;
        let _ = std::fs::remove_file(&wav);
        list.push_str(&format!("file '{}'\n", bg.file_name().unwrap().to_string_lossy()));
    }
    let list_path = dir.join("list.txt");
    std::fs::write(&list_path, list).map_err(|e| e.to_string())?;
    let out = work.join("background.wav");
    let mut c = tools::command(&ff);
    c.current_dir(&dir).args(["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i", "list.txt", "-c", "copy"]).arg(&out);
    run(c)?;
    progress(1.0);
    Ok(out)
}

#[cfg(feature = "stems")]
mod imp {
    use super::*;
    use std::sync::Mutex;

    type Cb = Box<dyn Fn(f32) + Send>;
    static SPLIT_CB: Mutex<Option<Cb>> = Mutex::new(None);
    static DL_CB: Mutex<Option<Box<dyn Fn(u64, u64) + Send>>> = Mutex::new(None);

    /// Зворотні виклики бібліотеки можна задати лише раз, тож вони пересилають у наші.
    fn hook() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            stem_splitter_core::set_split_progress_callback(|p| {
                if let stem_splitter_core::SplitProgress::Chunks { percent, .. } = p {
                    if let Some(cb) = SPLIT_CB.lock().unwrap().as_ref() {
                        cb(percent / 100.0);
                    }
                }
            });
            stem_splitter_core::set_download_progress_callback(|d, t| {
                if let Some(cb) = DL_CB.lock().unwrap().as_ref() {
                    cb(d, t);
                }
            });
        });
    }

    pub fn split(wav: &Path, out_dir: &Path, progress: &dyn Fn(f32)) -> Result<Vec<PathBuf>, String> {
        hook();
        std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
        // прогрес приходить з потоку бібліотеки: передаємо через канал
        let (tx, rx) = std::sync::mpsc::channel::<f32>();
        *SPLIT_CB.lock().unwrap() = Some(Box::new(move |p| { let _ = tx.send(p); }));
        let (wav_s, out_s) = (wav.to_string_lossy().to_string(), out_dir.to_string_lossy().to_string());
        let h = std::thread::spawn(move || {
            stem_splitter_core::split_file(&wav_s, stem_splitter_core::SplitOptions {
                output_dir: out_s,
                model_name: MODEL.into(),
                manifest_url_override: None,
            })
        });
        while !h.is_finished() {
            while let Ok(p) = rx.try_recv() {
                progress(p.clamp(0.0, 1.0));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        *SPLIT_CB.lock().unwrap() = None;
        let r = h.join().map_err(|_| "stem splitter panicked".to_string())?.map_err(|e| e.to_string())?;
        Ok(vec![PathBuf::from(r.drums_path), PathBuf::from(r.bass_path), PathBuf::from(r.other_path)])
    }

    pub fn model_dir() -> Option<PathBuf> {
        stem_splitter_core::io::paths::models_cache_dir().ok()
    }

    pub fn download(progress: &dyn Fn(u64, u64)) -> Result<(), String> {
        hook();
        let (tx, rx) = std::sync::mpsc::channel::<(u64, u64)>();
        *DL_CB.lock().unwrap() = Some(Box::new(move |d, t| { let _ = tx.send((d, t)); }));
        let h = std::thread::spawn(|| stem_splitter_core::ensure_model(MODEL, None).map(|_| ()).map_err(|e| e.to_string()));
        while !h.is_finished() {
            while let Ok((d, t)) = rx.try_recv() {
                progress(d, t);
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        *DL_CB.lock().unwrap() = None;
        h.join().map_err(|_| "download panicked".to_string())?
    }
}

#[cfg(not(feature = "stems"))]
mod imp {
    use super::*;
    pub fn split(_: &Path, _: &Path, _: &dyn Fn(f32)) -> Result<Vec<PathBuf>, String> {
        Err(crate::i18n::t("stems.unavailable").into())
    }
    pub fn model_dir() -> Option<PathBuf> {
        None
    }
    pub fn download(_: &dyn Fn(u64, u64)) -> Result<(), String> {
        Err(crate::i18n::t("stems.unavailable").into())
    }
}

use imp::split;

/// Тека з моделлю та її розмір у байтах (0, якщо модель ще не завантажена).
pub fn model_status() -> (Option<PathBuf>, u64) {
    let dir = imp::model_dir();
    let size = dir.as_ref().and_then(|d| std::fs::read_dir(d).ok()).map(|rd| {
        rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("htdemucs")).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()
    }).unwrap_or(0);
    (dir, size)
}

/// Завантажує модель або оновлює її, якщо в маніфесті нова версія (перевірка SHA-256).
pub fn download_model(progress: &dyn Fn(u64, u64)) -> Result<(), String> {
    imp::download(progress)
}

/// Видаляє завантажені файли моделі.
pub fn delete_model() -> Result<u64, String> {
    let (Some(dir), _) = model_status() else { return Ok(0) };
    let mut freed = 0;
    for e in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
        if e.file_name().to_string_lossy().starts_with("htdemucs") {
            freed += e.metadata().map(|m| m.len()).unwrap_or(0);
            std::fs::remove_file(e.path()).map_err(|e| e.to_string())?;
        }
    }
    Ok(freed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_media_into_ten_minute_pieces() {
        assert_eq!(pieces(90.0), vec![(0.0, 90.0)]);
        let p = pieces(1500.0);
        assert_eq!(p, vec![(0.0, 600.0), (600.0, 600.0), (1200.0, 300.0)]);
        assert!((p.iter().map(|x| x.1).sum::<f64>() - 1500.0).abs() < 1e-9);
        assert_eq!(pieces(0.0).len(), 1);
    }
}
