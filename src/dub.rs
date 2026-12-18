//! Переклад транскрипту й озвучка відео чи аудіо.
//!
//! 1. Переклад Gemini 4 з усім контекстом, глосарієм та інструкціями профілю; кожен сегмент
//!    перекладається під свою тривалість (для озвучки), за бажання другий прохід редактора.
//! 2. Озвучка Gemini 3.8 TTS по сегментах (паралельно), підгонка тривалості (ffmpeg atempo до заданої межі),
//!    розміщення за мітками часу оригіналу без накладань.
//! 3. Зведення: оригінал тихо фоном (або без нього), нова доріжка першою, оригінальна другою,
//!    субтитри перекладу окремою доріжкою; відео не перекодовується.

use crate::genai::{ApiError, Client, TTS_RATE};
use crate::refine::{parse_numbered, Opts};
use crate::tools::{self, Tool};
use crate::transcribe::{Segment, Transcript};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub fn lang_name(code: &str) -> &'static str {
    if code.get(..2) == Some("en") { "English (British spelling)" } else { crate::langs::english(code) }
}

/// ISO 639-2 для метаданих доріжок.
pub fn iso3(code: &str) -> &'static str {
    match code.get(..2).unwrap_or("") {
        "uk" => "ukr",
        "en" => "eng",
        "pl" => "pol",
        "de" => "ger",
        "fr" => "fre",
        "es" => "spa",
        "it" => "ita",
        _ => "und",
    }
}

const TRANSLATE_SYSTEM: &str = "You are a senior conference translator and dubbing adapter. You translate faithfully and completely: \
every fact, number, name, negation and nuance is preserved, nothing is added. The result must sound like natural speech written by a \
native speaker, not like a word-for-word rendering. You follow the client's terminology exactly.";

const REVIEW_SYSTEM: &str = "You are a senior reviser of translations. You compare each source segment with its draft translation and \
fix mistranslations, omissions, additions, wrong terminology, wrong numbers and unnatural phrasing. You keep good segments unchanged.";

fn chunks(tr: &Transcript, max_chars: usize) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let (mut from, mut len) = (0usize, 0usize);
    for (i, s) in tr.segments.iter().enumerate() {
        len += s.text.len() + 16;
        if len > max_chars {
            out.push((from, i + 1));
            from = i + 1;
            len = 0;
        }
    }
    if from < tr.segments.len() {
        out.push((from, tr.segments.len()));
    }
    out
}

fn seg_line(tr: &Transcript, i: usize, with_dur: bool) -> String {
    let s = &tr.segments[i];
    if with_dur {
        let slot = tr.segments.get(i + 1).map(|n| n.start - s.start).unwrap_or(s.end - s.start).max(s.end - s.start);
        format!("[{i}] ({:.1}s) {}\n", slot.max(0.5), s.text)
    } else {
        format!("[{i}] {}\n", s.text)
    }
}

/// Переклад транскрипту частинами. Див. [`translate_cached`].
#[allow(clippy::too_many_arguments)]
pub fn translate(client: &Client, o: &Opts, tr: &Transcript, src: &str, tgt: &str, instruction: &str, context: &str,
                 for_dubbing: bool, review: bool, progress: &(dyn Fn(usize, usize) + Sync), cancel: &AtomicBool)
                 -> Result<(Transcript, (u64, u64)), ApiError> {
    translate_cached(client, o, tr, src, tgt, instruction, context, for_dubbing, review, None, progress, cancel)
        .map(|r| (r.transcript, r.used))
}

pub struct Translated {
    pub transcript: Transcript,
    pub used: (u64, u64),
    /// сегменти, які модель так і не повернула (лишився оригінал)
    pub missing: usize,
    /// частини, взяті з кешу попереднього запуску
    pub cached: usize,
    /// частини, для яких другий прохід редактора не вдався (лишилась чернетка)
    pub review_failed: usize,
}

/// Скільки частин перекладати одночасно.
const PARALLEL: usize = 3;
/// Розмір частини в символах: менші частини рідше впираються в ліміт відповіді й швидше повторюються.
const CHUNK_CHARS: usize = 6_000;

fn chunk_key(o: &Opts, tr: &Transcript, a: usize, b: usize, src: &str, tgt: &str, instruction: &str, context: &str, for_dubbing: bool, review: bool) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&o.model, &o.thinking, src, tgt, instruction, context, for_dubbing, review).hash(&mut h);
    for s in &tr.segments[a..b] {
        (&s.text, (s.end - s.start).to_bits()).hash(&mut h);
    }
    format!("{a:05}_{b:05}_{:016x}", h.finish())
}

/// Переклад транскрипту частинами, по кілька одночасно.
/// - Кожна частина має огляд початку запису й кінець попередньої частини оригіналу для зв'язності.
/// - Невдала частина повторюється; якщо не вдається, ділиться навпіл, а далі пробується з меншим «мисленням».
/// - Пропущені моделлю сегменти досилаються окремим запитом.
/// - Другий прохід редактора необов'язковий: якщо він не вдався, лишається чернетка.
/// - З `cache` готові частини зберігаються в теку і беруться звідти під час повторного запуску.
#[allow(clippy::too_many_arguments)]
pub fn translate_cached(client: &Client, o: &Opts, tr: &Transcript, src: &str, tgt: &str, instruction: &str, context: &str,
                        for_dubbing: bool, review: bool, cache: Option<&Path>, progress: &(dyn Fn(usize, usize) + Sync), cancel: &AtomicBool)
                        -> Result<Translated, ApiError> {
    let mut out = tr.clone();
    out.language = tgt.to_string();
    out.title = format!("{} ({})", tr.title, tgt.to_uppercase());
    let parts = chunks(tr, CHUNK_CHARS);
    let total = parts.len();
    let overview: String = tr.plain_text().chars().take(6_000).collect();
    if let Some(c) = cache {
        let _ = std::fs::create_dir_all(c);
    }
    let cancelled = || ApiError { status: 0, message: crate::i18n::t("trn.cancelled").into() };
    let header = |a: usize| -> String {
        let mut p = String::new();
        let _ = writeln!(p, "Translate from {} into {}.\n", lang_name(src), lang_name(tgt));
        if !instruction.trim().is_empty() {
            let _ = writeln!(p, "Client instructions and terminology (mandatory):\n<instructions>\n{}\n</instructions>\n", instruction.trim());
        }
        if !context.trim().is_empty() {
            let _ = writeln!(p, "Context:\n<context>\n{}\n</context>\n", context.trim());
        }
        let _ = writeln!(p, "Beginning of the recording, for orientation only:\n<overview>\n{overview}\n</overview>\n");
        if a > 0 {
            let prev: String = (a.saturating_sub(4)..a).map(|i| format!("{}\n", tr.segments[i].text)).collect();
            let _ = writeln!(p, "The source text just before these segments, for continuity only (do not translate it):\n{prev}");
        }
        p.push_str("Rules:\n- Output one line per segment as `[n] translation`, same numbers and order; never merge, split or skip segments.\n\
- Keep personal names as spoken; transliterate them properly for the target language. Keep acronyms as in the instructions.\n\
- Write numbers, dates and units the way they are normally spoken in the target language.\n");
        if for_dubbing {
            p.push_str("- This translation will be voiced over the original video. The number in brackets is the time available for the segment. \
Keep each translation speakable within roughly that time: prefer concise natural wording over literal length, but never drop meaning.\n\
- Remove filler words, false starts and repetitions of the speaker.\n");
        }
        p.push_str("\nSegments:\n");
        p
    };
    // переклад набору сегментів з повторами, поділом і досиланням пропущених
    let used = Mutex::new((0u64, 0u64));
    let add = |r: &crate::genai::GenOut| { let mut u = used.lock().unwrap(); u.0 += r.tokens_in; u.1 += r.tokens_out; };
    fn run_range(client: &Client, o: &Opts, tr: &Transcript, idx: &[usize], header: &dyn Fn(usize) -> String, for_dubbing: bool,
                 add: &dyn Fn(&crate::genai::GenOut), cancel: &AtomicBool, depth: u32) -> Result<std::collections::BTreeMap<usize, String>, ApiError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(ApiError { status: 0, message: crate::i18n::t("trn.cancelled").into() });
        }
        let mut p = header(idx[0]);
        for &i in idx {
            p.push_str(&seg_line(tr, i, for_dubbing));
        }
        let thinking = if depth >= 2 { "low" } else { o.thinking.as_str() };
        match client.generate(&o.model, TRANSLATE_SYSTEM, &p, false, thinking) {
            Ok(r) => {
                add(&r);
                Ok(parse_numbered(&r.text).into_iter().filter(|(i, t)| idx.contains(i) && !t.trim().is_empty()).collect())
            }
            Err(e) if e.status == 0 && e.message == crate::i18n::t("trn.cancelled") => Err(e),
            Err(e) if depth < 3 && (e.retryable() || e.message.starts_with("empty response")) => {
                log::warn!("translate {}–{}: {e}; splitting", idx[0], idx[idx.len() - 1]);
                if idx.len() > 3 {
                    let (l, r) = idx.split_at(idx.len() / 2);
                    let mut m = run_range(client, o, tr, l, header, for_dubbing, add, cancel, depth + 1)?;
                    m.extend(run_range(client, o, tr, r, header, for_dubbing, add, cancel, depth + 1)?);
                    Ok(m)
                } else {
                    run_range(client, o, tr, idx, header, for_dubbing, add, cancel, depth + 1)
                }
            }
            Err(e) => Err(e),
        }
    }
    let results: Mutex<Vec<Option<Vec<String>>>> = Mutex::new(vec![None; total]);
    let failure: Mutex<Option<ApiError>> = Mutex::new(None);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::atomic::AtomicUsize::new(0);
    let (missing, cached, review_failed) = (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0));
    progress(0, total);
    std::thread::scope(|sc| {
        for _ in 0..PARALLEL.min(total.max(1)) {
            sc.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                if k >= total || cancel.load(Ordering::Relaxed) || failure.lock().unwrap().is_some() {
                    break;
                }
                let (a, b) = parts[k];
                let key = chunk_key(o, tr, a, b, src, tgt, instruction, context, for_dubbing, review);
                let file = cache.map(|c| c.join(format!("{key}.json")));
                if let Some(v) = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok()).filter(|v| v.len() == b - a) {
                    results.lock().unwrap()[k] = Some(v);
                    cached.fetch_add(1, Ordering::Relaxed);
                    progress(done.fetch_add(1, Ordering::Relaxed) + 1, total);
                    continue;
                }
                let idx: Vec<usize> = (a..b).collect();
                let r = run_range(client, o, tr, &idx, &header, for_dubbing, &add, cancel, 0).and_then(|mut m| {
                    // досилання пропущених
                    let lost: Vec<usize> = idx.iter().copied().filter(|i| !m.contains_key(i)).collect();
                    if !lost.is_empty() {
                        if let Ok(more) = run_range(client, o, tr, &lost, &header, for_dubbing, &add, cancel, 2) {
                            m.extend(more);
                        }
                    }
                    Ok(m)
                });
                let mut m = match r {
                    Ok(m) => m,
                    Err(e) => { failure.lock().unwrap().get_or_insert(e); break; }
                };
                let mut texts: Vec<String> = (a..b).map(|i| m.remove(&i).unwrap_or_else(|| {
                    missing.fetch_add(1, Ordering::Relaxed);
                    tr.segments[i].text.clone()
                })).collect();
                if review && !cancel.load(Ordering::Relaxed) {
                    let mut q = String::new();
                    let _ = writeln!(q, "Source language: {}. Target language: {}.\n", lang_name(src), lang_name(tgt));
                    if !instruction.trim().is_empty() {
                        let _ = writeln!(q, "Client instructions and terminology (mandatory):\n<instructions>\n{}\n</instructions>\n", instruction.trim());
                    }
                    q.push_str("For each segment you get the source (S) and the draft (T). Return the final translation of every segment as \
`[n] text`, one per line, same numbers and order.\n\n");
                    for i in a..b {
                        let _ = writeln!(q, "[{i}] S: {}\n[{i}] T: {}", tr.segments[i].text, texts[i - a]);
                    }
                    match client.generate(&o.model, REVIEW_SYSTEM, &q, false, &o.thinking) {
                        Ok(r) => {
                            add(&r);
                            for (i, t) in parse_numbered(&r.text) {
                                let t = t.trim_start_matches("T:").trim().to_string();
                                if i >= a && i < b && !t.is_empty() && !t.starts_with("S:") {
                                    texts[i - a] = t;
                                }
                            }
                        }
                        Err(e) => {
                            log::warn!("review {a}–{b}: {e}; keeping the draft");
                            review_failed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                if let Some(f) = &file {
                    let _ = std::fs::write(f, serde_json::to_string(&texts).unwrap_or_default());
                }
                results.lock().unwrap()[k] = Some(texts);
                progress(done.fetch_add(1, Ordering::Relaxed) + 1, total);
            });
        }
    });
    if let Some(e) = failure.into_inner().unwrap() {
        return Err(e);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    for (k, r) in results.into_inner().unwrap().into_iter().enumerate() {
        let (a, _) = parts[k];
        for (j, t) in r.ok_or_else(cancelled)?.into_iter().enumerate() {
            out.segments[a + j].text = t;
        }
    }
    Ok(Translated { transcript: out, used: used.into_inner().unwrap(), missing: missing.into_inner(), cached: cached.into_inner(),
                    review_failed: review_failed.into_inner() })
}

#[derive(Clone, Debug, Default)]
pub struct DubOpts {
    pub tts_model: String,
    pub voice: String,
    /// Різні голоси для різних мовців (за порядком появи), якщо не порожньо.
    pub speaker_voices: Vec<String>,
    pub style: String,
    pub max_speed: f32,
    /// «gemini» або «local» (OpenAI-сумісний сервер озвучки)
    pub engine: String,
    pub local_url: String,
    pub local_model: String,
    pub local_voice: String,
    /// голоси за описом голосів мовців оригіналу (Voice design)
    pub voice_design: bool,
    /// мовець → ідентифікатор створеного голосу
    pub designed: Vec<(String, String)>,
}

fn atempo(samples: &[i16], ratio: f32, tmp: &Path) -> Option<Vec<i16>> {
    let ff = tools::find(Tool::Ffmpeg)?;
    let id = format!("{:x}", samples.len() ^ (ratio * 1000.0) as usize ^ std::process::id() as usize);
    let (inp, outp) = (tmp.join(format!("t{id}_in.wav")), tmp.join(format!("t{id}_out.wav")));
    let spec = hound::WavSpec { channels: 1, sample_rate: TTS_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    {
        let mut w = hound::WavWriter::create(&inp, spec).ok()?;
        for &s in samples { w.write_sample(s).ok()?; }
        w.finalize().ok()?;
    }
    let ok = tools::command(&ff).args(["-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(&inp)
        .args(["-filter:a", &format!("atempo={ratio:.3}"), "-ar", &TTS_RATE.to_string(), "-ac", "1"]).arg(&outp)
        .status().map(|s| s.success()).unwrap_or(false);
    let r = if ok { hound::WavReader::open(&outp).ok().map(|mut r| r.samples::<i16>().filter_map(Result::ok).collect()) } else { None };
    let _ = std::fs::remove_file(&inp);
    let _ = std::fs::remove_file(&outp);
    r
}

/// Обрізає тишу на початку й у кінці фрази TTS.
fn trim_silence(s: &[i16]) -> &[i16] {
    let thr = 300i16;
    let a = s.iter().position(|x| x.abs() > thr).unwrap_or(0).saturating_sub(TTS_RATE as usize / 50);
    let b = s.iter().rposition(|x| x.abs() > thr).map(|i| (i + TTS_RATE as usize / 25).min(s.len())).unwrap_or(s.len());
    if a < b { &s[a..b] } else { s }
}

/// Призначення голосу за мовцем.
pub fn voice_for(o: &DubOpts, speakers: &mut Vec<String>, speaker: &str) -> String {
    if o.engine == "local" {
        return o.local_voice.clone();
    }
    if let Some((_, id)) = o.designed.iter().find(|(s, _)| s == speaker) {
        return id.clone();
    }
    if o.speaker_voices.is_empty() || speaker.is_empty() {
        return o.voice.clone();
    }
    let idx = match speakers.iter().position(|s| s == speaker) {
        Some(i) => i,
        None => { speakers.push(speaker.to_string()); speakers.len() - 1 }
    };
    o.speaker_voices[idx % o.speaker_voices.len()].clone()
}

/// Позиції фраз на часовій шкалі: не раніше за оригінал і не поверх попередньої фрази.
/// Повертає (початок у семплах, коефіцієнт прискорення).
pub fn plan(segs: &[Segment], lens: &[usize], max_speed: f32) -> Vec<(usize, f32)> {
    let rate = TTS_RATE as f64;
    let mut cursor = 0usize;
    let mut out = vec![];
    for (i, s) in segs.iter().enumerate() {
        let want = (s.start * rate) as usize;
        let start = want.max(cursor);
        let next = segs.get(i + 1).map(|n| (n.start * rate) as usize).unwrap_or(usize::MAX);
        let avail = next.saturating_sub(start).max((0.4 * rate) as usize) + (0.25 * rate) as usize;
        let len = lens[i];
        let ratio = if len > avail { (len as f32 / avail as f32).min(max_speed).max(1.0) } else { 1.0 };
        let new_len = (len as f32 / ratio) as usize;
        cursor = start + new_len + (0.08 * rate) as usize;
        out.push((start, ratio));
    }
    out
}

/// Озвучка перекладеного транскрипту у WAV 24 кГц. Повертає тривалість, с.
/// Озвучка одного сегмента з кешем у `tmp` (повторний запуск не платить удруге) і повторами.
/// Якщо голос за описом не спрацював, береться готовий голос.
fn speak(client: &Client, o: &DubOpts, text: &str, voice: &str, tmp: &Path, cancel: &AtomicBool) -> Result<Vec<i16>, String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&o.engine, &o.tts_model, &o.local_model, voice, &o.style, text).hash(&mut h);
    let file = tmp.join(format!("seg_{:016x}.pcm", h.finish()));
    if let Ok(b) = std::fs::read(&file) {
        if !b.is_empty() {
            return Ok(b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect());
        }
    }
    let mut last = String::new();
    let fallback = if o.engine != "local" && o.designed.iter().any(|(_, v)| v == voice) { Some(o.voice.clone()) } else { None };
    // запит сам повторюється при збоях мережі й лімітах; тут ще одна спроба (запасним голосом, якщо є)
    for attempt in 0..2 {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("trn.cancelled").into());
        }
        let v = if attempt >= 1 { fallback.as_deref().unwrap_or(voice) } else { voice };
        let r = if o.engine == "local" {
            crate::vtx::local_tts(&o.local_url, &o.local_model, v, text)
        } else {
            client.tts(&o.tts_model, text, v, &o.style).map_err(|e| e.to_string())
        };
        match r {
            Ok(pcm) if !pcm.is_empty() => {
                let pcm = trim_silence(&pcm).to_vec();
                let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
                let _ = std::fs::write(&file, bytes);
                return Ok(pcm);
            }
            Ok(_) => last = "empty audio".into(),
            Err(e) => last = e,
        }
        std::thread::sleep(std::time::Duration::from_secs(2 + 3 * attempt as u64));
    }
    Err(last)
}

/// Озвучує сегменти й зводить доріжку. Повертає тривалість і кількість сегментів, які не вдалося озвучити
/// (на їхньому місці тиша; завдання не зупиняється через окремі фрази).
/// `progress(готово, усього, помилок)` викликається щопівсекунди, поки фрази озвучуються.
pub fn synthesize(client: &Client, o: &DubOpts, tr: &Transcript, out_wav: &Path, tmp: &Path,
                  progress: &dyn Fn(usize, usize, usize), cancel: &AtomicBool) -> Result<(f64, usize), String> {
    std::fs::create_dir_all(tmp).map_err(|e| e.to_string())?;
    let n = tr.segments.len();
    let spec = hound::WavSpec { channels: 1, sample_rate: TTS_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(out_wav, spec).map_err(|e| e.to_string())?;
    let mut written = 0usize;
    let mut speakers = vec![];
    let voices: Vec<String> = tr.segments.iter().map(|s| voice_for(o, &mut speakers, &s.speaker)).collect();
    const WINDOW: usize = 24;
    let mut overflow_cursor = 0usize;
    let mut failed = 0usize;
    for w0 in (0..n).step_by(WINDOW) {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("trn.cancelled").into());
        }
        let w1 = (w0 + WINDOW).min(n);
        progress(w0, n, failed);
        // паралельний синтез вікна (4 потоки)
        let results: Arc<Mutex<Vec<Option<Result<Vec<i16>, String>>>>> = Arc::new(Mutex::new(vec![None; w1 - w0]));
        let next = Arc::new(std::sync::atomic::AtomicUsize::new(w0));
        let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let bad = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        std::thread::scope(|sc| {
            // локальний сервер зазвичай обробляє запити по одному
            let threads = if o.engine == "local" { 1 } else { 4 };
            let mut hs = vec![];
            for _ in 0..threads {
                let (results, next, voices, done, bad) = (results.clone(), next.clone(), &voices, done.clone(), bad.clone());
                hs.push(sc.spawn(move || loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= w1 || cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let text = tr.segments[i].text.trim();
                    let r = if text.is_empty() { Ok(vec![]) } else { speak(client, o, text, &voices[i], tmp, cancel) };
                    if r.is_err() { bad.fetch_add(1, Ordering::Relaxed); }
                    results.lock().unwrap()[i - w0] = Some(r);
                    done.fetch_add(1, Ordering::Relaxed);
                }));
            }
            // прогрес по кожній фразі, а не лише по вікнах
            let mut last = usize::MAX;
            while hs.iter().any(|h| !h.is_finished()) {
                let d = done.load(Ordering::Relaxed);
                if d != last {
                    last = d;
                    progress(w0 + d, n, failed + bad.load(Ordering::Relaxed));
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        });
        let res = Arc::try_unwrap(results).map_err(|_| "internal")?.into_inner().unwrap();
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("trn.cancelled").into());
        }
        let mut clips = vec![];
        for (k, r) in res.into_iter().enumerate() {
            match r.unwrap_or_else(|| Err("cancelled".into())) {
                Ok(c) => clips.push(c),
                Err(e) => {
                    // один збій не зупиняє озвучку, але суцільні збої (ключ, ліміти) зупиняють
                    log::warn!("tts segment {}: {e}", w0 + k);
                    failed += 1;
                    if failed > 5 && failed * 4 > w1 {
                        return Err(e);
                    }
                    clips.push(vec![]);
                }
            }
        }
        // план для вікна з урахуванням уже записаного
        let lens: Vec<usize> = clips.iter().map(|c| c.len()).collect();
        let mut positions = plan(&tr.segments[w0..w1], &lens, o.max_speed);
        // зсув, якщо попереднє вікно залізло далі
        let shift = overflow_cursor.saturating_sub(positions.first().map(|p| p.0).unwrap_or(0));
        if shift > 0 {
            let mut c = overflow_cursor;
            for (k, p) in positions.iter_mut().enumerate() {
                p.0 = p.0.max(c);
                c = p.0 + (lens[k] as f32 / p.1) as usize;
            }
        }
        for (k, clip) in clips.into_iter().enumerate() {
            let (start, ratio) = positions[k];
            let clip = if ratio > 1.02 { atempo(&clip, ratio, tmp).unwrap_or(clip) } else { clip };
            while written < start {
                w.write_sample(0i16).map_err(|e| e.to_string())?;
                written += 1;
            }
            for s in &clip {
                w.write_sample(*s).map_err(|e| e.to_string())?;
            }
            written += clip.len();
            overflow_cursor = written + (0.08 * TTS_RATE as f64) as usize;
        }
    }
    // доповнити тишею до кінця оригіналу
    let end = (tr.duration_s * TTS_RATE as f64) as usize;
    while written < end {
        w.write_sample(0i16).map_err(|e| e.to_string())?;
        written += 1;
    }
    w.finalize().map_err(|e| e.to_string())?;
    progress(n, n, failed);
    Ok((written as f64 / TTS_RATE as f64, failed))
}

/// Голоси за описом (Voice design) для мовців оригіналу. Голос не копіюється: модель описує його
/// словами (стать, вік, тембр, темп), і Gemini TTS створює новий схожий за характером голос.
/// Повертає пари мовець → ідентифікатор і текст з описами для теки результатів.
#[allow(clippy::too_many_arguments)]
pub fn design_voices(client: &Client, text_model: &str, tts_model: &str, tr: &Transcript, media: &Path, tgt: &str, tmp: &Path,
                     progress: &dyn Fn(usize, usize), cancel: &AtomicBool) -> Result<(Vec<(String, String)>, String), String> {
    let ff = tools::find(Tool::Ffmpeg).ok_or("ffmpeg not found")?;
    std::fs::create_dir_all(tmp).map_err(|e| e.to_string())?;
    // мовці за порядком появи; для кожного найдовший сегмент (до 25 с)
    let mut order: Vec<String> = vec![];
    for s in &tr.segments {
        if !order.contains(&s.speaker) {
            order.push(s.speaker.clone());
        }
    }
    order.truncate(6);
    let lang = match tgt { "uk" => "uk-UA", "en" => "en-GB", "pl" => "pl-PL", "de" => "de-DE", "fr" => "fr-FR", "es" => "es-ES", "it" => "it-IT", o => o };
    let mut out = vec![];
    let mut notes = String::new();
    for (k, spk) in order.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("trn.cancelled").into());
        }
        progress(k, order.len());
        let Some(seg) = tr.segments.iter().filter(|s| &s.speaker == spk).max_by(|a, b| (a.end - a.start).total_cmp(&(b.end - b.start))) else { continue };
        let dur = (seg.end - seg.start).clamp(3.0, 25.0);
        let clip = tmp.join(format!("voice_{k}.ogg"));
        let ok = tools::command(&ff).args(["-hide_banner", "-loglevel", "error", "-y", "-ss", &format!("{:.2}", seg.start), "-t", &format!("{dur:.2}"), "-i"])
            .arg(media).args(["-vn", "-ac", "1", "-ar", "24000", "-c:a", "libopus", "-b:a", "32k"]).arg(&clip)
            .status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            continue;
        }
        let file = client.upload(&clip, "audio/ogg").map_err(|e| e.to_string())?;
        let desc = client.generate_with_file(text_model, "You write casting briefs for voice actors.",
            "Describe the voice of the speaker in this clip in one or two English sentences for a voice-casting brief: \
perceived gender, approximate age, pitch, timbre, pace, energy and speaking style. Do not mention the words spoken, \
any names or the accent. Output only the description.", &file);
        client.delete(&file);
        let _ = std::fs::remove_file(&clip);
        let desc = match desc {
            Ok(d) => d.text.trim().replace('\n', " "),
            Err(e) => { log::warn!("voice description: {e}"); continue; }
        };
        let name = if spk.is_empty() { "Narrator".to_string() } else { format!("Speaker {}", k + 1) };
        match client.create_voice(tts_model, &name, &desc, lang) {
            Ok(id) => {
                let _ = writeln!(notes, "{}: {desc}", if spk.is_empty() { name.clone() } else { crate::transcribe::speaker_name(spk) });
                out.push((spk.clone(), id));
            }
            Err(e) => log::warn!("voice design: {e}"),
        }
    }
    progress(order.len(), order.len());
    Ok((out, notes))
}

/// Зведення: нова доріжка (з оригіналом фоном), оригінальна доріжка другою, субтитри перекладу.
/// Відео копіюється без перекодування. Повертає шлях результату.
#[allow(clippy::too_many_arguments)]
/// `background`: доріжка фону без голосу (HT-Demucs); без неї під озвучку кладеться приглушений оригінал.
pub fn mux(original: &Path, dub_wav: &Path, srt: Option<&Path>, out_base: &Path, bg_volume: f32, keep_original: bool,
           has_video: bool, src: &str, tgt: &str, background: Option<&Path>) -> Result<PathBuf, String> {
    let ff = tools::find(Tool::Ffmpeg).ok_or("ffmpeg not found")?;
    let dur = crate::media::duration(original).unwrap_or(0.0);
    let try_ext = |ext: &str| -> Result<PathBuf, String> {
        let out = out_base.with_extension(ext);
        let mut c = tools::command(&ff);
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(original).arg("-i").arg(dub_wav);
        // входи: 0 оригінал, 1 озвучка, далі фон (якщо є) і субтитри
        let mut next = 2;
        let bg_in = background.map(|b| {
            c.arg("-i").arg(b);
            next += 1;
            next - 1
        });
        let with_subs = has_video && srt.is_some();
        let subs_in = next;
        if let (true, Some(s)) = (with_subs, srt) {
            c.arg("-i").arg(s);
        }
        let filter = if let Some(i) = bg_in {
            // фон без голосу: на повній гучності, під озвучкою
            format!("[{i}:a:0]aresample=48000[bg];[1:a]aresample=48000,apad[d];[bg][d]amix=inputs=2:duration=first:normalize=0[mix]")
        } else if bg_volume > 0.001 {
            format!("[0:a:0]volume={bg_volume:.3},aresample=48000[bg];[1:a]aresample=48000,apad[d];[bg][d]amix=inputs=2:duration=first:normalize=0[mix]")
        } else {
            "[1:a]aresample=48000,apad[mix]".to_string()
        };
        c.args(["-filter_complex", &filter]);
        if has_video {
            c.args(["-map", "0:v:0", "-c:v", "copy"]);
        }
        c.args(["-map", "[mix]"]);
        if keep_original {
            c.args(["-map", "0:a:0"]);
        }
        c.args(["-c:a", "aac", "-b:a", "160k", "-metadata:s:a:0", &format!("language={}", iso3(tgt)), "-disposition:a:0", "default"]);
        if keep_original {
            c.args(["-metadata:s:a:1", &format!("language={}", iso3(src)), "-disposition:a:1", "0"]);
        }
        if with_subs {
            c.args(["-map", &format!("{subs_in}:0"), "-c:s", if ext == "mp4" { "mov_text" } else { "srt" }, "-metadata:s:s:0", &format!("language={}", iso3(tgt))]);
        }
        if dur > 0.0 {
            c.args(["-t", &format!("{dur:.3}")]);
        }
        let o = c.arg(&out).output().map_err(|e| e.to_string())?;
        if o.status.success() { Ok(out) } else {
            let _ = std::fs::remove_file(&out);
            Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("ffmpeg failed").to_string())
        }
    };
    if has_video {
        try_ext("mp4").or_else(|e| { log::warn!("mux mp4: {e}; trying mkv"); try_ext("mkv") })
    } else {
        try_ext("m4a")
    }
}

/// Чи є у файлі відеодоріжка (не обкладинка).
pub fn has_video(path: &Path) -> bool {
    let Some(probe) = tools::find(Tool::Ffprobe) else { return false };
    tools::command(&probe)
        .args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=codec_name:stream_disposition=attached_pic", "-of", "csv=p=0"])
        .arg(path).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().any(|l| !l.trim().is_empty() && !l.ends_with(",1") && !l.contains("mjpeg") && !l.contains("png")))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(s: f64, e: f64) -> Segment { Segment { start: s, end: e, speaker: String::new(), text: "x".into() } }

    #[test]
    fn plans_without_overlap_and_speeds_up() {
        let r = TTS_RATE as usize;
        let segs = vec![seg(0.0, 2.0), seg(2.0, 4.0), seg(10.0, 12.0)];
        // перша фраза 3 с у слоті 2 с: прискорення до межі 1.3, друга зсувається
        let p = plan(&segs, &[3 * r, r, r], 1.3);
        assert_eq!(p[0].0, 0);
        assert!((p[0].1 - 1.3).abs() < 0.01, "{p:?}");
        assert!(p[1].0 > 2 * r, "{p:?}");
        assert_eq!(p[2], ((10 * r), 1.0));
    }

    #[test]
    fn assigns_voices_by_speaker() {
        let mut o = DubOpts { voice: "Kore".into(), speaker_voices: vec!["Charon".into(), "Kore".into()], max_speed: 1.3, ..Default::default() };
        let mut sp = vec![];
        assert_eq!(voice_for(&o, &mut sp, "spk_2"), "Charon");
        assert_eq!(voice_for(&o, &mut sp, "spk_1"), "Kore");
        assert_eq!(voice_for(&o, &mut sp, "spk_2"), "Charon");
        assert_eq!(voice_for(&o, &mut sp, ""), "Kore");
        o.designed = vec![("spk_1".into(), "voicekey_1".into())];
        assert_eq!(voice_for(&o, &mut sp, "spk_1"), "voicekey_1");
        assert_eq!(voice_for(&o, &mut sp, "spk_2"), "Charon");
        o.engine = "local".into();
        o.local_voice = "v0".into();
        assert_eq!(voice_for(&o, &mut sp, "spk_1"), "v0");
    }

    #[test]
    fn trims_silence() {
        let mut s = vec![0i16; 2400];
        s.extend(vec![5000i16; 1000]);
        s.extend(vec![0i16; 4800]);
        let t = trim_silence(&s);
        assert!(t.len() < 3000 && t.len() > 1000, "{}", t.len());
    }

    /// Потребує ffmpeg: зведення відео з новою доріжкою, оригіналом і субтитрами.
    #[test]
    fn muxes_video() {
        let Some(ff) = tools::find(Tool::Ffmpeg) else { return };
        let dir = std::env::temp_dir().join(format!("strila-dub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.mp4");
        assert!(tools::command(&ff).args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "sine=f=300:d=6", "-f", "lavfi",
            "-i", "testsrc=s=160x120:d=6", "-shortest", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-y"]).arg(&src).status().unwrap().success());
        assert!(has_video(&src));
        let wav = dir.join("dub.wav");
        let spec = hound::WavSpec { channels: 1, sample_rate: TTS_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        for i in 0..TTS_RATE * 4 { w.write_sample(((i as f32 * 0.05).sin() * 8000.0) as i16).unwrap(); }
        w.finalize().unwrap();
        let srt = dir.join("t.srt");
        std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:02,000\nПривіт\n").unwrap();
        let out = mux(&src, &wav, Some(&srt), &dir.join("out"), 0.15, true, true, "en", "uk", None).unwrap();
        assert!(out.extension().unwrap() == "mp4");
        let probe = tools::find(Tool::Ffprobe).unwrap();
        let o = tools::command(&probe).args(["-v", "error", "-show_entries", "stream=codec_type:stream_tags=language", "-of", "csv=p=0"]).arg(&out).output().unwrap();
        let s = String::from_utf8_lossy(&o.stdout);
        assert!(s.contains("video") && s.contains("audio,ukr") && s.contains("audio,eng") && s.contains("subtitle,ukr"), "{s}");
        let d = crate::media::duration(&out).unwrap();
        assert!((d - 6.0).abs() < 0.3, "{d}");
        // з окремою доріжкою фону: входи зсуваються, субтитри мають лишитися
        let bg = dir.join("bg.wav");
        assert!(tools::command(&ff).args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "sine=f=120:d=6", "-ac", "2", "-y"]).arg(&bg).status().unwrap().success());
        let out2 = mux(&src, &wav, Some(&srt), &dir.join("out2"), 0.15, false, true, "en", "uk", Some(&bg)).unwrap();
        let o = tools::command(&probe).args(["-v", "error", "-show_entries", "stream=codec_type:stream_tags=language", "-of", "csv=p=0"]).arg(&out2).output().unwrap();
        let s2 = String::from_utf8_lossy(&o.stdout);
        assert!(s2.contains("video") && s2.contains("audio,ukr") && !s2.contains("audio,eng") && s2.contains("subtitle,ukr"), "{s2}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn translates_in_parallel_with_split_and_cache() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        // відповідь перекладає кожен сегмент запиту; запити з понад трьома сегментами, що містять сегмент 7,
        // повертаються порожніми (як недороблена довга генерація), тож частина має поділитися навпіл
        let calls = Arc::new(AtomicUsize::new(0));
        let c2 = calls.clone();
        let base = crate::testutil::serve(Arc::new(move |_: &str, body: &str| {
            c2.fetch_add(1, Ordering::SeqCst);
            let v: serde_json::Value = serde_json::from_str(body).unwrap();
            let text = v["contents"][0]["parts"][0]["text"].as_str().unwrap_or("").to_string();
            let segs = text.split("Segments:\n").nth(1).unwrap_or("");
            let ids: Vec<usize> = segs.lines().filter_map(|l| l.strip_prefix('[')?.split(']').next()?.parse().ok()).collect();
            if ids.len() > 3 && ids.contains(&7) {
                return (200, serde_json::json!({"candidates": [{"content": {"parts": []}, "finishReason": "MAX_TOKENS"}]}).to_string());
            }
            let out: String = ids.iter().map(|i| format!("[{i}] переклад {i}\n")).collect();
            (200, serde_json::json!({"candidates": [{"content": {"parts": [{"text": out}]}, "finishReason": "STOP"}]}).to_string())
        }));
        let client = Client::with_base("k", &base);
        let segs: Vec<Segment> = (0..40).map(|i| Segment { start: i as f64 * 3.0, end: i as f64 * 3.0 + 2.5, speaker: String::new(),
                                                            text: format!("Sentence number {i} {}", "word ".repeat(60)) }).collect();
        let tr = Transcript { segments: segs, timed: true, duration_s: 120.0, ..Default::default() };
        let o = Opts { model: "m".into(), thinking: "high".into(), search: false };
        let cache = std::env::temp_dir().join(format!("strila_trcache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let r = translate_cached(&client, &o, &tr, "en", "uk", "", "", true, false, Some(&cache), &|_, _| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(r.missing, 0);
        assert_eq!(r.cached, 0);
        for (i, s) in r.transcript.segments.iter().enumerate() {
            assert_eq!(s.text, format!("переклад {i}"));
        }
        let first = calls.load(Ordering::SeqCst);
        // повторний запуск бере всі частини з кешу, без запитів
        let r2 = translate_cached(&client, &o, &tr, "en", "uk", "", "", true, false, Some(&cache), &|_, _| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(r2.cached, chunks(&tr, CHUNK_CHARS).len());
        assert_eq!(calls.load(Ordering::SeqCst), first);
        assert_eq!(r2.transcript.segments[7].text, "переклад 7");
        let _ = std::fs::remove_dir_all(&cache);
    }
}
