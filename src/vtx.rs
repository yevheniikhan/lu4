//! Переклад відео: сценарії від локального безкоштовного до преміум, етапи воркфлоу з прогресом,
//! оцінка вартості та локальні рушії (OpenAI-сумісні сервери: Ollama / llama.cpp для перекладу,
//! ZONOS3-Mini чи інший сервер `/v1/audio/speech` для озвучки).
//!
//! Локальним серверам ключ Google ніколи не передається.

use crate::config::Settings;
use crate::transcribe::{JobSpec, Source, Transcript};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const PRESETS: &[&str] = &["local", "economy", "standard", "premium"];

/// Застосовує сценарій до налаштувань перекладу відео.
pub fn apply(s: &mut Settings, preset: &str) {
    let stems = crate::stems::AVAILABLE;
    s.trn_preset = preset.to_string();
    s.trn_translate = true;
    s.trn_dub = true;
    s.trn_timestamps = true;
    s.trn_smart = false;
    match preset {
        "local" => {
            s.trn_engine = "whisper".into();
            s.trn_diarization = false;
            s.trn_proofread = false;
            s.trn_auto_glossary = false;
            s.trn_gloss_pause = false;
            s.trn_translate_engine = "local".into();
            s.trn_review = false;
            s.trn_tts_engine = "local".into();
            s.trn_voice_design = false;
            s.trn_bg_separate = stems;
            s.trn_max_speed = 1.3;
        }
        "economy" => {
            s.trn_engine = "gemini".into();
            s.trn_diarization = false;
            s.trn_proofread = false;
            s.trn_auto_glossary = true;
            s.trn_gloss_model = "gemini-3.5-flash-lite".into();
            s.trn_gloss_search = false;
            s.trn_gloss_pause = false;
            s.trn_translate_engine = "gemini".into();
            s.trn_text_model = "gemini-3.5-flash-lite".into();
            s.trn_thinking = "low".into();
            s.trn_review = false;
            s.trn_tts_engine = "gemini".into();
            s.trn_tts_model = "gemini-3.8-flash-lite-tts".into();
            s.trn_voice_design = false;
            s.trn_bg_separate = false;
            s.trn_max_speed = 1.3;
        }
        "premium" => {
            s.trn_engine = "gemini".into();
            s.trn_diarization = true;
            s.trn_proofread = true;
            s.trn_search = true;
            s.trn_auto_glossary = true;
            s.trn_gloss_model = "gemini-4-carbon".into();
            s.trn_gloss_search = true;
            s.trn_gloss_pause = true;
            s.trn_translate_engine = "gemini".into();
            s.trn_text_model = "gemini-4-carbon".into();
            s.trn_thinking = "high".into();
            s.trn_review = true;
            s.trn_tts_engine = "gemini".into();
            s.trn_tts_model = "gemini-3.8-flash-tts".into();
            s.trn_voice_design = true;
            s.trn_bg_separate = stems;
            s.trn_max_speed = 1.25;
        }
        _ => {
            // standard
            s.trn_preset = "standard".into();
            s.trn_engine = "gemini".into();
            s.trn_diarization = true;
            s.trn_proofread = true;
            s.trn_search = false;
            s.trn_auto_glossary = true;
            s.trn_gloss_model = "gemini-4-hydrogen".into();
            s.trn_gloss_search = true;
            s.trn_gloss_pause = false;
            s.trn_translate_engine = "gemini".into();
            s.trn_text_model = "gemini-4-hydrogen".into();
            s.trn_thinking = "medium".into();
            s.trn_review = false;
            s.trn_tts_engine = "gemini".into();
            s.trn_tts_model = "gemini-3.8-flash-tts".into();
            s.trn_voice_design = false;
            s.trn_bg_separate = stems;
            s.trn_max_speed = 1.3;
        }
    }
}

/// Який сценарій відповідає поточним налаштуванням (None: змінено вручну).
pub fn current(s: &Settings) -> Option<&'static str> {
    PRESETS.iter().copied().find(|p| {
        let mut x = s.clone();
        apply(&mut x, p);
        x.trn_engine == s.trn_engine && x.trn_diarization == s.trn_diarization && x.trn_proofread == s.trn_proofread
            && x.trn_auto_glossary == s.trn_auto_glossary && x.trn_gloss_pause == s.trn_gloss_pause
            && x.trn_translate_engine == s.trn_translate_engine && x.trn_review == s.trn_review
            && x.trn_tts_engine == s.trn_tts_engine && x.trn_voice_design == s.trn_voice_design
            && (x.trn_translate_engine == "local" || x.trn_text_model == s.trn_text_model)
            && (x.trn_tts_engine == "local" || x.trn_tts_model == s.trn_tts_model)
            && (!x.trn_auto_glossary || x.trn_gloss_model == s.trn_gloss_model)
            && x.trn_bg_separate == s.trn_bg_separate
    })
}

// ------------------------------------------------------------------ вартість

/// Ціна моделі за 1 млн токенів (вхід, вихід), USD. `y2027`: ціни з 1.1.2027 (Flash і TTS дорожчають удвічі).
pub fn price(model: &str, y2027: bool) -> (f64, f64) {
    let k = if y2027 { 2.0 } else { 1.0 };
    match model {
        "gemini-3.5-flash-lite" => (0.30, 2.50),
        "gemini-3.8-flash" => (0.75 * k, 3.75 * k),
        "gemini-4-hydrogen" => (1.50, 7.50),
        "gemini-4-neon" => (3.0, 15.0),
        "gemini-4-carbon" | "gemini-4-argon" => (4.0, 20.0),
        "gemini-3.8-flash-tts" => (0.50 * k, 9.0 * k),
        "gemini-3.8-flash-lite-tts" => (0.50 * k, 6.0 * k),
        _ => (2.0, 10.0),
    }
}

fn think(level: &str) -> f64 {
    match level { "high" => 3.0, "medium" => 2.0, _ => 1.2 }
}

/// Орієнтовна вартість хвилини відео, USD: (до 31.12.2026, з 1.1.2027).
/// Розрахунок: ~160 слів мовлення на хвилину, переклад частинами з оглядом тексту, 25 аудіотокенів на секунду озвучки.
pub fn estimate(s: &Settings) -> (f64, f64) {
    let one = |y: bool| -> f64 {
        let mut usd = 0.0;
        let tok = |model: &str, i: f64, o: f64| { let (pi, po) = price(model, y); (i * pi + o * po) / 1e6 };
        if s.trn_engine != "whisper" {
            usd += 0.005; // Gemini Transcribe
        }
        let th = think(&s.trn_thinking);
        if s.trn_auto_glossary {
            usd += tok(&s.trn_gloss_model, 400.0, 120.0 * 2.0);
        }
        if s.trn_proofread {
            usd += tok(&s.trn_text_model, 900.0, 300.0 * th);
        }
        if s.trn_translate_engine != "local" {
            let pass = tok(&s.trn_text_model, 900.0, 320.0 * th);
            usd += pass * if s.trn_review { 2.0 } else { 1.0 };
        }
        if s.trn_dub && s.trn_tts_engine != "local" {
            usd += tok(&s.trn_tts_model, 320.0, 25.0 * 60.0 * 0.85);
        }
        usd
    };
    (one(false), one(true))
}

/// Вартість хвилини за цінами, чинними сьогодні.
pub fn estimate_today(s: &Settings) -> f64 {
    use chrono::Datelike;
    let (now, next) = estimate(s);
    if chrono::Local::now().year() >= 2027 { next } else { now }
}

// ------------------------------------------------------------------ етапи

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Running,
    /// чекає на користувача (перевірка глосарія, підтвердження витрат)
    Waiting,
    Done,
    Skipped,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub id: &'static str,
    /// чим виконується: модель або рушій
    pub detail: String,
    pub state: StepState,
    pub progress: f32,
    pub note: String,
}

fn step(id: &'static str, detail: impl Into<String>) -> Step {
    Step { id, detail: detail.into(), state: StepState::Pending, progress: 0.0, note: String::new() }
}

/// Етапи завдання в порядку виконання, з моделями обраного сценарію.
pub fn plan(spec: &JobSpec) -> Vec<Step> {
    use crate::i18n::t;
    let mut v = vec![];
    let media = !matches!(spec.source, Source::Text { .. });
    if matches!(spec.source, Source::Url(_)) {
        v.push(step("download", "yt-dlp"));
    }
    if media {
        let d = if spec.engine == "whisper" {
            format!("Whisper {} · {}", spec.whisper_model, t("wf.local"))
        } else if spec.diarization {
            format!("{} · {}", crate::genai::TRANSCRIBE_MODEL, t("wf.speakers"))
        } else {
            crate::genai::TRANSCRIBE_MODEL.to_string()
        };
        v.push(step("asr", d));
    }
    let tr = spec.translate || spec.dub;
    if tr && spec.auto_glossary {
        v.push(step("glossary", if spec.gloss_search { format!("{} + Google Search", spec.gloss_model) } else { spec.gloss_model.clone() }));
        if spec.auto_mode {
            v.push(step("review", format!("{} · {}", spec.gloss_model, t("wf.auto"))));
        } else if spec.gloss_pause {
            v.push(step("review", t("wf.you")));
        }
    }
    if spec.cost_limit > 0.0 && tr && media {
        v.push(step("cost", if spec.auto_mode { format!("≤ USD {:.2} · {}", spec.cost_limit, t("wf.autostop")) } else { format!("≤ USD {:.2}", spec.cost_limit) }));
    }
    if spec.proofread {
        v.push(step("proofread", if spec.search { format!("{} + Google Search", spec.text_model) } else { spec.text_model.clone() }));
    }
    if tr {
        let d = if spec.translate_engine == "local" {
            format!("{} · {}", spec.local_llm_model, t("wf.local"))
        } else if spec.review {
            format!("{} + {}", spec.text_model, t("wf.editor"))
        } else {
            spec.text_model.clone()
        };
        v.push(step("translate", d));
    }
    if spec.dub {
        if spec.dub_opts.engine != "local" && spec.dub_opts.voice_design {
            v.push(step("voices", format!("{} → Voice design", spec.text_model)));
        }
        let d = if spec.dub_opts.engine == "local" {
            format!("{} · {}", spec.dub_opts.local_model, t("wf.local"))
        } else {
            spec.dub_opts.tts_model.clone()
        };
        v.push(step("tts", d));
        v.push(step("background", if spec.bg_separate { "HT-Demucs".to_string() } else { t("wf.ducked").to_string() }));
        v.push(step("mux", "ffmpeg"));
    }
    if spec.summary_short || spec.summary_detailed {
        v.push(step("summary", spec.text_model.clone()));
    }
    v
}

// ------------------------------------------------------------------ локальні сервери

/// Чи адреса веде на цей комп'ютер. Для інших адрес без https інтерфейс попереджає:
/// текст і звук ідуть мережею відкрито.
pub fn is_loopback(url: &str) -> bool {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split(['/', '?']).next().unwrap_or("");
    let host = if host.starts_with('[') { host.split(']').next().unwrap_or("").trim_start_matches('[') } else { host.split(':').next().unwrap_or("") };
    matches!(host.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1") || host.starts_with("127.")
}

pub fn insecure_remote(url: &str) -> bool {
    !is_loopback(url) && !url.trim().to_ascii_lowercase().starts_with("https://")
}

fn local_agent(read_s: u64) -> ureq::Agent {
    crate::net::agent_builder()
        .try_proxy_from_env(false)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(read_s))
        .build()
}

fn base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

/// Моделі OpenAI-сумісного сервера (`GET /models`).
pub fn local_models(url: &str) -> Result<Vec<String>, String> {
    let v: Value = local_agent(15).get(&format!("{}/models", base(url))).call().map_err(|e| e.to_string())?
        .into_json().map_err(|e| e.to_string())?;
    let mut out: Vec<String> = v["data"].as_array().or(v["models"].as_array()).cloned().unwrap_or_default().iter()
        .filter_map(|m| m["id"].as_str().or(m["name"].as_str()).or(m.as_str()).map(String::from)).collect();
    out.sort();
    Ok(out)
}

fn lang_plain(code: &str) -> &'static str {
    match code.get(..2).unwrap_or("") {
        "uk" => "Ukrainian", "en" => "English", "pl" => "Polish", "de" => "German", "fr" => "French",
        "es" => "Spanish", "it" => "Italian", _ => "the target language",
    }
}

/// Пари глосарія з інструкції, зібраної `build_instruction` (рядки `- "a" → "b"`).
pub fn pairs_from_instruction(instr: &str) -> Vec<(String, String)> {
    instr.lines().filter_map(|l| {
        let l = l.trim().strip_prefix("- \"")?;
        let (a, b) = l.split_once("\" → \"")?;
        Some((a.to_string(), b.trim_end_matches('"').to_string()))
    }).collect()
}

/// Запит у форматі TranslateGemma (працює й з іншими моделями).
pub fn local_prompt(text: &str, src: &str, tgt: &str, terms: &[(String, String)]) -> String {
    let (sl, tl) = (lang_plain(src), lang_plain(tgt));
    let low = text.to_lowercase();
    let used: Vec<String> = terms.iter().filter(|(a, _)| low.contains(&a.to_lowercase())).take(20)
        .map(|(a, b)| format!("{a} = {b}")).collect();
    let mut p = format!("You are a professional {sl} ({src}) to {tl} ({tgt}) translator. Your goal is to accurately convey the meaning and \
nuances of the original {sl} text while adhering to {tl} grammar, vocabulary, and cultural sensitivities.\n");
    if !used.is_empty() {
        p.push_str(&format!("Use these term translations: {}.\n", used.join("; ")));
    }
    p.push_str(&format!("Produce only the {tl} translation, without any additional explanations or commentary. \
Please translate the following {sl} text into {tl}:\n\n\n{text}"));
    p
}

fn local_chat(url: &str, model: &str, prompt: &str) -> Result<String, String> {
    let body = json!({"model": model, "messages": [{"role": "user", "content": prompt}], "temperature": 0.1, "stream": false});
    let v: Value = local_agent(600).post(&format!("{}/chat/completions", base(url))).send_json(body).map_err(|e| e.to_string())?
        .into_json().map_err(|e| e.to_string())?;
    let t = v["choices"][0]["message"]["content"].as_str().unwrap_or("").trim().to_string();
    if t.is_empty() { Err("empty response".into()) } else { Ok(t) }
}

/// Переклад локальною моделлю, по сегменту, з термінами глосарія, що трапляються в сегменті.
#[allow(clippy::too_many_arguments)]
pub fn translate_local(url: &str, model: &str, tr: &Transcript, src: &str, tgt: &str, instruction: &str,
                       progress: &dyn Fn(usize, usize), cancel: &AtomicBool) -> Result<Transcript, String> {
    let terms = pairs_from_instruction(instruction);
    let mut out = tr.clone();
    out.language = tgt.to_string();
    out.title = format!("{} ({})", tr.title, tgt.to_uppercase());
    let n = tr.segments.len();
    for (i, s) in tr.segments.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("trn.cancelled").into());
        }
        progress(i, n);
        if s.text.trim().is_empty() {
            continue;
        }
        let t = local_chat(url, model, &local_prompt(&s.text, src, tgt, &terms))?;
        out.segments[i].text = t.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    }
    progress(n, n);
    Ok(out)
}

/// Голоси локального сервера озвучки: `/v2/speakers` (ZONOS3-Mini) або `/voices`.
pub fn local_voices(url: &str) -> Result<Vec<String>, String> {
    let b = base(url);
    let root = b.trim_end_matches("/v1").to_string();
    let a = local_agent(15);
    let v: Value = a.get(&format!("{root}/v2/speakers")).call().or_else(|_| a.get(&format!("{b}/voices")).call())
        .map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    let arr = v.as_array().cloned().or_else(|| v["speakers"].as_array().cloned()).or_else(|| v["voices"].as_array().cloned()).unwrap_or_default();
    Ok(arr.iter().filter_map(|x| x.as_str().or(x["id"].as_str()).or(x["name"].as_str()).map(String::from)).collect())
}

/// Озвучка локальним сервером (`POST /audio/speech`, WAV). Повертає PCM 24 кГц.
pub fn local_tts(url: &str, model: &str, voice: &str, text: &str) -> Result<Vec<i16>, String> {
    let mut body = json!({"model": model, "input": text, "response_format": "wav"});
    if !voice.trim().is_empty() {
        body["voice"] = json!(voice.trim());
    }
    let r = local_agent(300).post(&format!("{}/audio/speech", base(url))).send_json(body).map_err(|e| e.to_string())?;
    let mime = r.content_type().to_string();
    let mut bytes = vec![];
    std::io::Read::read_to_end(&mut r.into_reader(), &mut bytes).map_err(|e| e.to_string())?;
    crate::genai::decode_tts_audio(if mime.contains("wav") || bytes.starts_with(b"RIFF") { "audio/wav" } else { &mime }, &bytes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn presets_round_trip_and_cost_grows() {
        let mut s = Settings::default();
        let mut last = -1.0;
        for p in PRESETS {
            apply(&mut s, p);
            assert_eq!(current(&s), Some(*p), "{p}");
            let (now, next) = estimate(&s);
            assert!(now > last, "{p}: {now} <= {last}");
            assert!(next >= now);
            last = now;
        }
        assert_eq!(estimate({ apply(&mut s, "local"); &s }).0, 0.0);
        s.trn_review = !s.trn_review;
        assert_eq!(current(&s), None);
    }

    #[test]
    fn plan_follows_scenario() {
        let mut s = Settings::default();
        apply(&mut s, "premium");
        let mut spec = JobSpec { source: Source::Url("https://example.org/v".into()), translate: true, dub: true,
                                 auto_glossary: true, gloss_pause: true, gloss_model: "m".into(), cost_limit: 2.0,
                                 diarization: true, review: true, text_model: "gemini-4-carbon".into(), ..Default::default() };
        spec.dub_opts.voice_design = true;
        spec.dub_opts.tts_model = "gemini-3.8-flash-tts".into();
        let ids: Vec<&str> = plan(&spec).iter().map(|s| s.id).collect();
        assert_eq!(ids, ["download", "asr", "glossary", "review", "cost", "translate", "voices", "tts", "background", "mux"]);
        spec.dub_opts.engine = "local".into();
        spec.translate_engine = "local".into();
        spec.auto_glossary = false;
        spec.source = Source::File("a.mp4".into());
        let ids: Vec<&str> = plan(&spec).iter().map(|s| s.id).collect();
        assert_eq!(ids, ["asr", "cost", "translate", "tts", "background", "mux"]);
        // автоматичний режим: перевірку глосарія робить модель, межа витрат стає автостопом
        spec.auto_glossary = true;
        spec.auto_mode = true;
        let p = plan(&spec);
        let review = p.iter().find(|s| s.id == "review").unwrap();
        assert!(review.detail.starts_with("m · "), "{}", review.detail);
        assert!(p.iter().find(|s| s.id == "cost").unwrap().detail.contains("USD 2.00 · "));
    }

    #[test]
    fn local_helpers() {
        assert!(is_loopback("http://localhost:11434/v1"));
        assert!(is_loopback("http://127.0.0.1:1919/v1"));
        assert!(is_loopback("http://[::1]:8080"));
        assert!(!is_loopback("http://192.168.1.5:11434/v1"));
        assert!(insecure_remote("http://192.168.1.5:11434/v1"));
        assert!(!insecure_remote("https://gpu.example.org/v1"));
        let instr = "Glossary:\n- \"solar panel\" → \"сонячна панель\"\n- \"ACME\" → \"ACME\"\nother";
        let pairs = pairs_from_instruction(instr);
        assert_eq!(pairs.len(), 2);
        let p = local_prompt("The solar panel works.", "en", "uk", &pairs);
        assert!(p.contains("solar panel = сонячна панель") && !p.contains("ACME"));
        assert!(p.ends_with("\n\n\nThe solar panel works."));
    }

    /// Імітація OpenAI-сумісного сервера: переклад і озвучка через справжні HTTP-запити.
    pub(crate) fn fake_server() -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut buf = vec![0u8; 65536];
                let mut got = 0;
                let (head, body) = loop {
                    let n = c.read(&mut buf[got..]).unwrap_or(0);
                    if n == 0 { break (String::new(), String::new()); }
                    got += n;
                    let t = String::from_utf8_lossy(&buf[..got]).to_string();
                    if let Some(i) = t.find("\r\n\r\n") {
                        let len = t.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                        if got >= i + 4 + len { break (t[..i].to_string(), t[i + 4..].to_string()); }
                    }
                };
                let (ctype, out): (&str, Vec<u8>) = if head.starts_with("GET /v1/models") {
                    ("application/json", br#"{"data":[{"id":"translategemma:12b"}]}"#.to_vec())
                } else if head.starts_with("POST /v1/chat/completions") {
                    let v: Value = serde_json::from_str(&body).unwrap();
                    let prompt = v["messages"][0]["content"].as_str().unwrap_or("").to_string();
                    let src = prompt.rsplit("\n\n\n").next().unwrap_or("");
                    let reply = format!("UK: {src}{}", if prompt.contains("solar panel = сонячна панель") { " [term]" } else { "" });
                    ("application/json", json!({"choices": [{"message": {"content": reply}}]}).to_string().into_bytes())
                } else if head.starts_with("POST /v1/audio/speech") {
                    let mut w = std::io::Cursor::new(vec![]);
                    {
                        let spec = hound::WavSpec { channels: 1, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
                        let mut ww = hound::WavWriter::new(&mut w, spec).unwrap();
                        for i in 0..4800 { ww.write_sample(((i as f32 * 0.05).sin() * 8000.0) as i16).unwrap(); }
                        ww.finalize().unwrap();
                    }
                    ("audio/wav", w.into_inner())
                } else {
                    ("text/plain", b"not found".to_vec())
                };
                let status = if ctype == "text/plain" { "404 Not Found" } else { "200 OK" };
                let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len());
                let _ = c.write_all(&out);
            }
        });
        format!("http://{addr}/v1")
    }

    #[test]
    fn local_servers_end_to_end() {
        let url = fake_server();
        assert_eq!(local_models(&url).unwrap(), vec!["translategemma:12b".to_string()]);
        let tr = Transcript { segments: vec![
            crate::transcribe::Segment { start: 0.0, end: 2.0, speaker: String::new(), text: "The solar panel works.".into() },
            crate::transcribe::Segment { start: 2.0, end: 3.0, speaker: String::new(), text: "Thanks.".into() },
        ], timed: true, ..Default::default() };
        let instr = "Terminology:\n- \"solar panel\" → \"сонячна панель\"";
        let out = translate_local(&url, "translategemma:12b", &tr, "en", "uk", instr, &|_, _| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(out.segments[0].text, "UK: The solar panel works. [term]");
        assert_eq!(out.segments[1].text, "UK: Thanks.");
        assert_eq!(out.language, "uk");
        // 0.1 с WAV 48 кГц → 2400 семплів 24 кГц
        let pcm = local_tts(&url, "zonos3", "", "Привіт").unwrap();
        assert!((2350..=2450).contains(&pcm.len()), "{}", pcm.len());
    }
}
