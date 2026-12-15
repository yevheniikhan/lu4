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
    match code.get(..2).unwrap_or("") {
        "uk" => "Ukrainian",
        "en" => "English (British spelling)",
        "pl" => "Polish",
        "de" => "German",
        "fr" => "French",
        "es" => "Spanish",
        "it" => "Italian",
        _ => "the target language",
    }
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

/// Переклад сегментів. `instruction`: інструкції й глосарій профілю для цього напрямку.
#[allow(clippy::too_many_arguments)]
pub fn translate(client: &Client, o: &Opts, tr: &Transcript, src: &str, tgt: &str, instruction: &str, context: &str,
                 for_dubbing: bool, review: bool, progress: &dyn Fn(usize, usize), cancel: &AtomicBool)
                 -> Result<(Transcript, (u64, u64)), ApiError> {
    let mut used = (0u64, 0u64);
    let mut out = tr.clone();
    out.language = tgt.to_string();
    out.title = format!("{} ({})", tr.title, tgt.to_uppercase());
    let parts = chunks(tr, 9_000);
    let total = parts.len() * if review { 2 } else { 1 };
    // короткий огляд усього тексту для контексту кожної частини
    let overview: String = tr.plain_text().chars().take(6_000).collect();
    let mut step = 0;
    let mut prev_tail = String::new();
    for (a, b) in parts.iter().copied() {
        if cancel.load(Ordering::Relaxed) {
            return Err(ApiError { status: 0, message: crate::i18n::t("trn.cancelled").into() });
        }
        step += 1;
        progress(step, total);
        let mut p = String::new();
        let _ = writeln!(p, "Translate from {} into {}.\n", lang_name(src), lang_name(tgt));
        if !instruction.trim().is_empty() {
            let _ = writeln!(p, "Client instructions and terminology (mandatory):\n<instructions>\n{}\n</instructions>\n", instruction.trim());
        }
        if !context.trim().is_empty() {
            let _ = writeln!(p, "Context:\n<context>\n{}\n</context>\n", context.trim());
        }
        let _ = writeln!(p, "Beginning of the recording, for orientation only:\n<overview>\n{overview}\n</overview>\n");
        if !prev_tail.is_empty() {
            let _ = writeln!(p, "Previous translated segments, for continuity only (do not repeat them):\n{prev_tail}\n");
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
        for i in a..b {
            p.push_str(&seg_line(tr, i, for_dubbing));
        }
        let r = client.generate(&o.model, TRANSLATE_SYSTEM, &p, false, &o.thinking)?;
        used.0 += r.tokens_in;
        used.1 += r.tokens_out;
        let m = parse_numbered(&r.text);
        for i in a..b {
            if let Some(t) = m.get(&i).filter(|t| !t.is_empty()) {
                out.segments[i].text = t.clone();
            }
        }
        if review {
            step += 1;
            progress(step, total);
            let mut q = String::new();
            let _ = writeln!(q, "Source language: {}. Target language: {}.\n", lang_name(src), lang_name(tgt));
            if !instruction.trim().is_empty() {
                let _ = writeln!(q, "Client instructions and terminology (mandatory):\n<instructions>\n{}\n</instructions>\n", instruction.trim());
            }
            q.push_str("For each segment you get the source (S) and the draft (T). Return the final translation of every segment as \
`[n] text`, one per line, same numbers and order.\n\n");
            for i in a..b {
                let _ = writeln!(q, "[{i}] S: {}\n[{i}] T: {}", tr.segments[i].text, out.segments[i].text);
            }
            let r = client.generate(&o.model, REVIEW_SYSTEM, &q, false, &o.thinking)?;
            used.0 += r.tokens_in;
            used.1 += r.tokens_out;
            for (i, t) in parse_numbered(&r.text) {
                let t = t.trim_start_matches("T:").trim().to_string();
                if i >= a && i < b && !t.is_empty() && !t.starts_with("S:") {
                    out.segments[i].text = t;
                }
            }
        }
        prev_tail = (b.saturating_sub(4)..b).map(|i| format!("[{i}] {}\n", out.segments[i].text)).collect();
    }
    Ok((out, used))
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
pub fn synthesize(client: &Client, o: &DubOpts, tr: &Transcript, out_wav: &Path, tmp: &Path,
                  progress: &dyn Fn(usize, usize), cancel: &AtomicBool) -> Result<f64, String> {
    std::fs::create_dir_all(tmp).map_err(|e| e.to_string())?;
    let n = tr.segments.len();
    let spec = hound::WavSpec { channels: 1, sample_rate: TTS_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(out_wav, spec).map_err(|e| e.to_string())?;
    let mut written = 0usize;
    let mut speakers = vec![];
    let voices: Vec<String> = tr.segments.iter().map(|s| voice_for(o, &mut speakers, &s.speaker)).collect();
    const WINDOW: usize = 24;
    let mut overflow_cursor = 0usize;
    for w0 in (0..n).step_by(WINDOW) {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("trn.cancelled").into());
        }
        let w1 = (w0 + WINDOW).min(n);
        progress(w0, n);
        // паралельний синтез вікна (4 потоки)
        let results: Arc<Mutex<Vec<Option<Result<Vec<i16>, String>>>>> = Arc::new(Mutex::new(vec![None; w1 - w0]));
        let next = Arc::new(std::sync::atomic::AtomicUsize::new(w0));
        std::thread::scope(|sc| {
            // локальний сервер зазвичай обробляє запити по одному
            let threads = if o.engine == "local" { 1 } else { 4 };
            for _ in 0..threads {
                let (results, next, voices) = (results.clone(), next.clone(), &voices);
                sc.spawn(move || loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= w1 || cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let text = tr.segments[i].text.trim();
                    let r = if text.is_empty() { Ok(vec![]) } else if o.engine == "local" {
                        crate::vtx::local_tts(&o.local_url, &o.local_model, &voices[i], text).map(|v| trim_silence(&v).to_vec())
                    } else {
                        client.tts(&o.tts_model, text, &voices[i], &o.style).map(|v| trim_silence(&v).to_vec()).map_err(|e| e.to_string())
                    };
                    results.lock().unwrap()[i - w0] = Some(r);
                });
            }
        });
        let res = Arc::try_unwrap(results).map_err(|_| "internal")?.into_inner().unwrap();
        let mut clips = vec![];
        for r in res {
            clips.push(r.unwrap_or_else(|| Err("cancelled".into()))?);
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
    progress(n, n);
    Ok(written as f64 / TTS_RATE as f64)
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
}
