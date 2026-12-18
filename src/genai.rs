//! Мінімальний REST-клієнт Gemini API для пакетних задач: завантаження файлів (Files API),
//! розпізнавання (gemini-transcribe-1) і генерація тексту (Gemini 4) з необов'язковим Google Search.

use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::time::Duration;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const BASE: &str = "https://generativelanguage.googleapis.com";
pub const TRANSCRIBE_MODEL: &str = "gemini-transcribe-1";
pub const TEXT_MODELS: &[&str] = &["gemini-3.5-flash-lite", "gemini-3.8-flash", "gemini-4-hydrogen", "gemini-4-neon", "gemini-4-carbon"];
pub const TTS_MODELS: &[&str] = &["gemini-3.8-flash-tts", "gemini-3.8-flash-lite-tts"];
/// Частота дискретизації відповіді TTS (WAV 24 кГц моно 16 біт).
pub const TTS_RATE: u32 = 24_000;

/// Ідентифікатор голосу з відповіді `voices.create`: `id`, `name` («voices/voice_…») або вкладений `voice`.
pub fn voice_id(v: &Value) -> Option<String> {
    for c in [&v["id"], &v["name"], &v["voice"]["id"], &v["voice"]["name"], &v["voice_key"], &v["voiceKey"]] {
        if let Some(s) = c.as_str().filter(|s| !s.is_empty()) {
            return Some(s.rsplit('/').next().unwrap_or(s).to_string());
        }
    }
    None
}

/// Аудіо з відповіді TTS: WAV (типово) або сирий PCM16 24 кГц.
pub fn decode_tts_audio(mime: &str, bytes: &[u8]) -> Result<Vec<i16>, String> {
    if bytes.starts_with(b"RIFF") || mime.contains("wav") {
        let mut r = hound::WavReader::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let spec = r.spec();
        let ch = spec.channels.max(1) as usize;
        let samples: Vec<i16> = r.samples::<i16>().filter_map(Result::ok).collect();
        let mono: Vec<i16> = if ch == 1 { samples } else { samples.chunks(ch).map(|c| (c.iter().map(|&x| x as i32).sum::<i32>() / ch as i32) as i16).collect() };
        if spec.sample_rate != TTS_RATE {
            // проста лінійна передискретизація (TTS і так 24 кГц)
            let ratio = spec.sample_rate as f64 / TTS_RATE as f64;
            let n = (mono.len() as f64 / ratio) as usize;
            return Ok((0..n).map(|i| {
                let x = i as f64 * ratio;
                let (a, f) = (x as usize, x.fract());
                let (s0, s1) = (mono[a.min(mono.len() - 1)] as f64, mono[(a + 1).min(mono.len() - 1)] as f64);
                (s0 + (s1 - s0) * f) as i16
            }).collect());
        }
        Ok(mono)
    } else {
        Ok(bytes.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect())
    }
}

#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.status > 0 { write!(f, "HTTP {}: {}", self.status, self.message) } else { write!(f, "{}", self.message) }
    }
}

impl ApiError {
    fn net(e: impl std::fmt::Display) -> Self {
        Self { status: 0, message: e.to_string() }
    }
    pub fn retryable(&self) -> bool {
        matches!(self.status, 0 | 429 | 500 | 502 | 503 | 504)
    }
    pub fn is_invalid_argument(&self) -> bool {
        self.status == 400
    }
}

type R<T> = Result<T, ApiError>;

#[derive(Debug, Clone)]
pub struct GFile {
    pub name: String,
    pub uri: String,
    pub mime: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Word {
    pub word: String,
    pub start: f64,
    pub end: f64,
}

/// Фрагмент відповіді розпізнавання: текст, мовець і слова з мітками часу (якщо просили).
#[derive(Debug, Clone, Default)]
pub struct TPart {
    pub text: String,
    pub speaker: String,
    pub language: String,
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Default)]
pub struct TranscribeCfg {
    /// "VERBATIM" або "SMART"
    pub mode: String,
    pub word_timestamps: bool,
    pub diarization: bool,
    pub language_codes: Vec<String>,
    pub vocabulary: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct GenOut {
    pub text: String,
    pub sources: Vec<(String, String)>,
    pub queries: Vec<String>,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

pub struct Client {
    base: String,
    key: String,
    agent: ureq::Agent,
    /// скасування роботи: запит перериваємо одразу, не чекаючи відповіді сервера
    cancel: Arc<AtomicBool>,
}

/// «1.250s» → 1.25
pub fn parse_offset(v: &Value) -> f64 {
    match v {
        Value::String(s) => s.trim_end_matches('s').parse().unwrap_or(0.0),
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Object(o) => {
            o.get("seconds").and_then(|x| x.as_str().map(|s| s.parse().unwrap_or(0.0)).or(x.as_f64())).unwrap_or(0.0)
                + o.get("nanos").and_then(Value::as_f64).unwrap_or(0.0) / 1e9
        }
        _ => 0.0,
    }
}

/// Розбирає відповідь generateContent моделі розпізнавання.
pub fn parse_transcription(v: &Value) -> Vec<TPart> {
    let mut out = vec![];
    let parts = v["candidates"][0]["content"]["parts"].as_array().cloned().unwrap_or_default();
    for p in parts {
        let at = p.get("audioTranscription").or_else(|| p.get("audio_transcription"));
        let mut tp = TPart { text: p["text"].as_str().unwrap_or("").to_string(), ..Default::default() };
        if let Some(a) = at {
            if tp.text.is_empty() {
                tp.text = a["text"].as_str().unwrap_or("").to_string();
            }
            tp.speaker = a.get("speakerLabel").or_else(|| a.get("speaker_label")).and_then(Value::as_str).unwrap_or("").to_string();
            tp.language = a.get("languageCode").or_else(|| a.get("language_code")).and_then(Value::as_str).unwrap_or("").to_string();
            for w in a["words"].as_array().cloned().unwrap_or_default() {
                tp.words.push(Word {
                    word: w["word"].as_str().unwrap_or("").to_string(),
                    start: parse_offset(w.get("startOffset").or_else(|| w.get("start_offset")).unwrap_or(&Value::Null)),
                    end: parse_offset(w.get("endOffset").or_else(|| w.get("end_offset")).unwrap_or(&Value::Null)),
                });
            }
        }
        if !tp.text.trim().is_empty() || !tp.words.is_empty() {
            out.push(tp);
        }
    }
    out
}

/// Текст, джерела й запити з відповіді generateContent.
/// Адреса підставного сервера для наскрізних тестів конвеєра.
#[cfg(test)]
pub static TEST_BASE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Скільки разів продовжувати одну генерацію за токеном (кожен крок до ~64 тис. токенів).
/// Скільки чекати відповіді на один запит генерації, перш ніж повторити його.
const STALL: Duration = Duration::from_secs(8 * 60);
/// Озвучка однієї фрази зазвичай триває секунди; довше мовчання означає завислий запит.
const TTS_STALL: Duration = Duration::from_secs(60);
const MAX_HOPS: usize = 24;

/// Токен продовження генерації: у кандидаті (camelCase чи snake_case) або на верхньому рівні.
pub fn continuation_token(v: &Value) -> Option<String> {
    let c = &v["candidates"][0];
    [&c["continuationToken"], &c["continuation_token"], &v["continuationToken"], &v["continuation_token"]]
        .iter().find_map(|x| x.as_str().filter(|s| !s.is_empty()).map(String::from))
}

pub fn parse_generation(v: &Value) -> GenOut {
    let c = &v["candidates"][0];
    let text = c["content"]["parts"].as_array().map(|ps| {
        ps.iter().filter(|p| !p["thought"].as_bool().unwrap_or(false)).filter_map(|p| p["text"].as_str()).collect::<String>()
    }).unwrap_or_default();
    let gm = &c["groundingMetadata"];
    let sources = gm["groundingChunks"].as_array().map(|a| a.iter().filter_map(|ch| {
        let w = &ch["web"];
        Some((w["title"].as_str().unwrap_or("").to_string(), w["uri"].as_str()?.to_string()))
    }).collect()).unwrap_or_default();
    let queries = gm["webSearchQueries"].as_array().map(|a| a.iter().filter_map(|q| q.as_str().map(String::from)).collect()).unwrap_or_default();
    let u = &v["usageMetadata"];
    GenOut {
        text,
        sources,
        queries,
        tokens_in: u["promptTokenCount"].as_u64().unwrap_or(0),
        tokens_out: u["candidatesTokenCount"].as_u64().unwrap_or(0) + u["thoughtsTokenCount"].as_u64().unwrap_or(0),
    }
}

impl Client {
    /// Клієнт для тестів з підставним сервером.
    #[cfg(test)]
    pub fn with_base(key: &str, base: &str) -> Self {
        let agent = crate::net::agent_builder().try_proxy_from_env(false).timeout_read(Duration::from_secs(30)).build();
        Self { base: base.trim_end_matches('/').to_string(), key: key.to_string(), agent, cancel: Default::default() }
    }

    /// Прапорець скасування роботи: генерація й очікування між спробами перериваються одразу.
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn cancel_err() -> ApiError {
        ApiError { status: 0, message: crate::i18n::t("trn.cancelled").into() }
    }

    /// Пауза між спробами, яку перериває скасування.
    fn pause(&self, d: Duration) -> R<()> {
        let t = std::time::Instant::now();
        while t.elapsed() < d {
            if self.cancelled() { return Err(Self::cancel_err()); }
            std::thread::sleep(Duration::from_millis(100).min(d));
        }
        Ok(())
    }

    pub fn new(key: &str) -> Self {
        #[cfg(test)]
        if let Some(b) = TEST_BASE.lock().unwrap().clone() {
            return Self::with_base(key, &b);
        }
        let agent = crate::net::agent_builder()
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(60 * 30))
            .timeout_write(Duration::from_secs(60 * 10))
            .build();
        Self { key: key.trim().to_string(), agent, base: BASE.to_string(), cancel: Default::default() }
    }

    fn err(r: ureq::Error) -> ApiError {
        match r {
            ureq::Error::Status(code, resp) => {
                let body = resp.into_string().unwrap_or_default();
                let msg = serde_json::from_str::<Value>(&body).ok()
                    .and_then(|v| v["error"]["message"].as_str().map(String::from))
                    .unwrap_or_else(|| body.chars().take(300).collect());
                ApiError { status: code, message: msg }
            }
            other => ApiError::net(other),
        }
    }

    fn post_json(&self, url: &str, body: &Value) -> R<Value> {
        self.post_json_stall(url, body, STALL)
    }

    /// Як `post_json`, але з власною межею мовчання моделі (озвучка однієї фрази не має чекати хвилинами).
    fn post_json_stall(&self, url: &str, body: &Value, stall: Duration) -> R<Value> {
        let mut delay = 2;
        let mut last = ApiError::net("no attempt");
        for _ in 0..4 {
            if self.cancelled() { return Err(Self::cancel_err()); }
            // запит іде в окремому потоці: скасування не чекає довгої генерації (відповідь просто відкидається)
            let (tx, rx) = std::sync::mpsc::channel();
            let (agent, url2, key, body2) = (self.agent.clone(), url.to_string(), self.key.clone(), body.clone());
            std::thread::Builder::new().name("genai-req".into()).spawn(move || {
                let r = agent.post(&url2).set("x-goog-api-key", &key).send_json(body2)
                    .map_err(Self::err).and_then(|r| r.into_json::<Value>().map_err(ApiError::net));
                let _ = tx.send(r);
            }).map_err(ApiError::net)?;
            let started = std::time::Instant::now();
            let res = loop {
                match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(r) => break r,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if self.cancelled() { return Err(Self::cancel_err()); }
                        // модель мовчить надто довго: відповідь відкидаємо, запит повторюється
                        if started.elapsed() > stall {
                            log::warn!("genai: no response in {} s, retrying", stall.as_secs());
                            break Err(ApiError::net(format!("no response in {} s", stall.as_secs())));
                        }
                    }
                    Err(_) => break Err(ApiError::net("request thread ended")),
                }
            };
            match res {
                Ok(v) => return Ok(v),
                Err(e) => {
                    last = e;
                    if !last.retryable() {
                        return Err(last);
                    }
                    self.pause(Duration::from_secs(delay))?;
                    delay *= 3;
                }
            }
        }
        Err(last)
    }

    /// Завантаження файлу через Files API (resumable, одним запитом) і очікування стану ACTIVE.
    pub fn upload(&self, path: &Path, mime: &str) -> R<GFile> {
        let base = &self.base;
        let mut bytes = vec![];
        std::fs::File::open(path).and_then(|mut f| f.read_to_end(&mut bytes)).map_err(ApiError::net)?;
        let display = path.file_name().and_then(|n| n.to_str()).unwrap_or("audio");
        let start = self.agent.post(&format!("{base}/upload/v1beta/files"))
            .set("x-goog-api-key", &self.key)
            .set("X-Goog-Upload-Protocol", "resumable")
            .set("X-Goog-Upload-Command", "start")
            .set("X-Goog-Upload-Header-Content-Length", &bytes.len().to_string())
            .set("X-Goog-Upload-Header-Content-Type", mime)
            .send_json(json!({"file": {"display_name": display}}))
            .map_err(Self::err)?;
        let upload_url = start.header("x-goog-upload-url").ok_or_else(|| ApiError::net("no upload URL"))?.to_string();
        let done = self.agent.post(&upload_url)
            .set("X-Goog-Upload-Offset", "0")
            .set("X-Goog-Upload-Command", "upload, finalize")
            .set("Content-Type", mime)
            .send_bytes(&bytes)
            .map_err(Self::err)?;
        let v: Value = done.into_json().map_err(ApiError::net)?;
        let f = &v["file"];
        let mut file = GFile {
            name: f["name"].as_str().unwrap_or("").to_string(),
            uri: f["uri"].as_str().unwrap_or("").to_string(),
            mime: f["mimeType"].as_str().unwrap_or(mime).to_string(),
        };
        let mut state = f["state"].as_str().unwrap_or("ACTIVE").to_string();
        for _ in 0..120 {
            if state != "PROCESSING" {
                break;
            }
            std::thread::sleep(Duration::from_secs(2));
            let v: Value = self.agent.get(&format!("{base}/v1beta/{}", file.name)).set("x-goog-api-key", &self.key)
                .call().map_err(Self::err)?.into_json().map_err(ApiError::net)?;
            state = v["state"].as_str().unwrap_or("ACTIVE").to_string();
            if let Some(u) = v["uri"].as_str() {
                file.uri = u.to_string();
            }
        }
        if state == "FAILED" {
            return Err(ApiError::net("file processing failed"));
        }
        Ok(file)
    }

    /// Видаляє завантажений файл (Google і так видаляє їх через 48 год).
    pub fn delete(&self, f: &GFile) {
        let base = &self.base;
        if !f.name.is_empty() {
            let _ = self.agent.delete(&format!("{base}/v1beta/{}", f.name)).set("x-goog-api-key", &self.key).call();
        }
    }

    pub fn transcribe_body(file: &GFile, cfg: &TranscribeCfg) -> Value {
        let mut tc = json!({});
        if !cfg.mode.is_empty() {
            tc["mode"] = json!(cfg.mode);
        }
        if cfg.word_timestamps {
            tc["wordTimestamp"] = json!(true);
        }
        if cfg.diarization {
            tc["diarization"] = json!(true);
        }
        if !cfg.language_codes.is_empty() {
            tc["languageCodes"] = json!(cfg.language_codes);
        }
        if !cfg.vocabulary.is_empty() {
            tc["customVocabulary"] = json!(cfg.vocabulary.iter().take(1000).collect::<Vec<_>>());
        }
        json!({
            "contents": [{"parts": [{"fileData": {"fileUri": file.uri, "mimeType": file.mime}}]}],
            "generationConfig": {"audioTranscriptionConfig": tc}
        })
    }

    /// Розпізнавання файлу. Якщо сервер відхиляє словник (несумісний з іншими опціями), повторює без нього.
    pub fn transcribe(&self, model: &str, file: &GFile, cfg: &TranscribeCfg) -> R<(Vec<TPart>, bool)> {
        let base = &self.base;
        let url = format!("{base}/v1beta/models/{model}:generateContent");
        match self.post_json(&url, &Self::transcribe_body(file, cfg)) {
            Ok(v) => Ok((parse_transcription(&v), true)),
            Err(e) if e.is_invalid_argument() && !cfg.vocabulary.is_empty() => {
                let mut c2 = cfg.clone();
                c2.vocabulary.clear();
                let v = self.post_json(&url, &Self::transcribe_body(file, &c2))?;
                Ok((parse_transcription(&v), false))
            }
            Err(e) => Err(e),
        }
    }

    /// Озвучення тексту (Gemini 3.8 TTS). `style`: напр. «calm, clear, measured»; порожньо = нейтрально.
    pub fn tts(&self, model: &str, text: &str, voice: &str, style: &str) -> R<Vec<i16>> {
        let base = &self.base;
        use base64::Engine as _;
        let url = format!("{base}/v1beta/models/{model}:generateContent");
        let mut part = json!({"text": text});
        if !style.trim().is_empty() {
            part["speech_metadata"] = json!({"style": style});
        }
        let body = json!({
            "contents": [{"role": "user", "parts": [part]}],
            "generationConfig": {"responseModalities": ["AUDIO"], "speechConfig": {"voiceConfig": {"voice": voice}}}
        });
        let v = match self.post_json_stall(&url, &body, TTS_STALL) {
            Ok(v) => v,
            // старіша схема голосу
            Err(e) if e.is_invalid_argument() => {
                let mut b2 = body.clone();
                b2["generationConfig"]["speechConfig"] = json!({"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": voice}}});
                self.post_json_stall(&url, &b2, TTS_STALL)?
            }
            Err(e) => return Err(e),
        };
        let parts = v["candidates"][0]["content"]["parts"].as_array().cloned().unwrap_or_default();
        let mut pcm = vec![];
        for p in parts {
            let d = p.get("inlineData").or_else(|| p.get("inline_data"));
            if let Some(d) = d {
                let mime = d["mimeType"].as_str().or(d["mime_type"].as_str()).unwrap_or("audio/wav");
                let bytes = base64::engine::general_purpose::STANDARD.decode(d["data"].as_str().unwrap_or("")).map_err(ApiError::net)?;
                pcm.extend(decode_tts_audio(mime, &bytes).map_err(ApiError::net)?);
            }
        }
        if pcm.is_empty() {
            return Err(ApiError::net(format!("no audio ({})", v["candidates"][0]["finishReason"].as_str().unwrap_or("empty"))));
        }
        Ok(pcm)
    }

    /// Перевірка ключа: перелік доступних моделей (ключ лише в заголовку). Повертає їхню кількість.
    pub fn check_key(&self) -> R<usize> {
        let base = &self.base;
        let v: Value = self.agent.get(&format!("{base}/v1beta/models?pageSize=200")).set("x-goog-api-key", &self.key)
            .call().map_err(Self::err)?.into_json().map_err(ApiError::net)?;
        Ok(v["models"].as_array().map(|a| a.len()).unwrap_or(0))
    }

    /// Генерація тексту з вкладеним файлом (аудіо чи відео з Files API).
    pub fn generate_with_file(&self, model: &str, system: &str, user: &str, file: &GFile) -> R<GenOut> {
        let base = &self.base;
        let url = format!("{base}/v1beta/models/{model}:generateContent");
        let mut body = json!({
            "contents": [{"role": "user", "parts": [{"fileData": {"fileUri": file.uri, "mimeType": file.mime}}, {"text": user}]}],
            "generationConfig": {"temperature": 0.2}
        });
        if !system.is_empty() {
            body["systemInstruction"] = json!({"parts": [{"text": system}]});
        }
        self.generate_body(&url, &body)
    }

    /// Голос за описом (Voice design, Gemini 3.8 TTS). Без зберігання: ключ голосу діє 7 днів.
    /// Повертає ідентифікатор, який передається замість назви готового голосу.
    pub fn create_voice(&self, tts_model: &str, name: &str, description: &str, language: &str) -> R<String> {
        let base = &self.base;
        let body = json!({
            "store": false,
            "voice": {
                "model": tts_model,
                "type": "prompted",
                "display_name": name,
                "language_code": language,
                "prompted": {"input": description}
            }
        });
        let v = self.post_json(&format!("{base}/v1beta/voices"), &body)?;
        voice_id(&v).ok_or_else(|| ApiError::net("no voice id in response"))
    }

    /// Генерація тексту. `search` вмикає Google Search; якщо модель його не підтримує, повторює без нього.
    pub fn generate(&self, model: &str, system: &str, user: &str, search: bool, thinking: &str) -> R<GenOut> {
        let base = &self.base;
        let url = format!("{base}/v1beta/models/{model}:generateContent");
        let mut body = json!({
            "contents": [{"role": "user", "parts": [{"text": user}]}],
            "generationConfig": {"temperature": 0.2, "maxOutputTokens": 65536}
        });
        if !system.is_empty() {
            body["systemInstruction"] = json!({"parts": [{"text": system}]});
        }
        if !thinking.is_empty() {
            body["generationConfig"]["thinkingConfig"] = json!({"thinkingLevel": thinking});
        }
        if search {
            body["tools"] = json!([{"googleSearch": {}}]);
        }
        match self.generate_body(&url, &body) {
            Err(e) if e.is_invalid_argument() && (search || !thinking.is_empty()) => {
                log::warn!("generate: {e}; retrying without search/thinking options");
                body.as_object_mut().unwrap().remove("tools");
                body["generationConfig"].as_object_mut().unwrap().remove("thinkingConfig");
                self.generate_body(&url, &body)
            }
            r => r,
        }
    }

    /// Виконує запит generateContent до кінця:
    /// - `finishReason: CONTINUATION` (довга генерація Gemini 4 дійшла до ліміту одного запиту) означає, що
    ///   генерація не завершена: той самий запит надсилається ще раз з `continuationToken`, частини тексту
    ///   склеюються;
    /// - порожня відповідь без продовження (STOP, MAX_TOKENS, збій) повторюється до двох разів.
    pub(crate) fn generate_body(&self, url: &str, body: &Value) -> R<GenOut> {
        let mut attempt = 0;
        let mut base = body.clone();
        'outer: loop {
            let mut acc = GenOut::default();
            let mut req = base.clone();
            let mut reason = String::new();
            for _hop in 0..MAX_HOPS {
                if self.cancelled() { return Err(Self::cancel_err()); }
                let v = self.post_json(url, &req)?;
                let part = parse_generation(&v);
                acc.text.push_str(&part.text);
                acc.sources.extend(part.sources);
                acc.queries.extend(part.queries);
                acc.tokens_in += part.tokens_in;
                acc.tokens_out += part.tokens_out;
                reason = v["candidates"][0]["finishReason"].as_str().or(v["promptFeedback"]["blockReason"].as_str()).unwrap_or("").to_string();
                match continuation_token(&v) {
                    Some(tok) if reason == "CONTINUATION" || reason.is_empty() => {
                        req["continuationToken"] = json!(tok);
                    }
                    _ => {
                        if !acc.text.trim().is_empty() {
                            return Ok(acc);
                        }
                        break;
                    }
                }
            }
            // порожньо: блокування не повторюємо, інше пробуємо ще раз
            let blocked = matches!(reason.as_str(), "SAFETY" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "RECITATION" | "SPII");
            attempt += 1;
            if blocked || attempt > 2 {
                return Err(ApiError::net(format!("empty response ({})", if reason.is_empty() { "empty" } else { &reason })));
            }
            // модель зіпсувала виклик інструмента (пошуку): повторюємо без інструментів
            if matches!(reason.as_str(), "MALFORMED_FUNCTION_CALL" | "UNEXPECTED_TOOL_CALL") {
                if let Some(o) = base.as_object_mut() {
                    o.remove("tools");
                    o.remove("toolConfig");
                }
            }
            log::warn!("generate: empty response ({reason}), retry {attempt}");
            self.pause(Duration::from_secs(3 * attempt))?;
            continue 'outer;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_transcription_response() {
        let v: Value = serde_json::from_str(r#"{"candidates":[{"content":{"parts":[
            {"text":"Hello there.","audioTranscription":{"speakerLabel":"spk_1","languageCode":"en-US",
              "words":[{"word":"Hello","startOffset":"0.100s","endOffset":"0.450s"},{"word":"there.","startOffset":"0.5s","endOffset":"0.9s"}]}},
            {"audioTranscription":{"speakerLabel":"spk_2","text":"Привіт.","words":[]}}
        ]}}]}"#).unwrap();
        let p = parse_transcription(&v);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].speaker, "spk_1");
        assert_eq!(p[0].words[1], Word { word: "there.".into(), start: 0.5, end: 0.9 });
        assert_eq!(p[1].text, "Привіт.");
    }

    #[test]
    fn parses_generation_with_grounding() {
        let v: Value = serde_json::from_str(r#"{"candidates":[{"content":{"parts":[{"text":"thinking","thought":true},{"text":"Answer"}]},
            "groundingMetadata":{"webSearchQueries":["northwind rail"],"groundingChunks":[{"web":{"uri":"https://example.org","title":"Example"}}]}}],
            "usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":5,"thoughtsTokenCount":7}}"#).unwrap();
        let g = parse_generation(&v);
        assert_eq!(g.text, "Answer");
        assert_eq!(g.sources, vec![("Example".to_string(), "https://example.org".to_string())]);
        assert_eq!(g.queries, vec!["northwind rail"]);
        assert_eq!((g.tokens_in, g.tokens_out), (10, 12));
    }

    #[test]
    fn decodes_wav_and_pcm() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = hound::WavWriter::new(&mut buf, hound::WavSpec { channels: 1, sample_rate: 24000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int }).unwrap();
            for i in 0..100i16 { w.write_sample(i).unwrap(); }
            w.finalize().unwrap();
        }
        let s = decode_tts_audio("audio/wav", buf.get_ref()).unwrap();
        assert_eq!(s.len(), 100);
        assert_eq!(s[99], 99);
        assert_eq!(decode_tts_audio("audio/l16", &[1, 0, 2, 0]).unwrap(), vec![1, 2]);
    }

    #[test]
    fn builds_transcribe_body() {
        let f = GFile { name: "files/x".into(), uri: "https://u".into(), mime: "audio/ogg".into() };
        let b = Client::transcribe_body(&f, &TranscribeCfg { mode: "VERBATIM".into(), word_timestamps: true, diarization: true,
            language_codes: vec!["uk-UA".into()], vocabulary: vec!["ACME".into()] });
        let tc = &b["generationConfig"]["audioTranscriptionConfig"];
        assert_eq!(tc["mode"], "VERBATIM");
        assert_eq!(tc["wordTimestamp"], true);
        assert_eq!(tc["customVocabulary"][0], "ACME");
        assert_eq!(b["contents"][0]["parts"][0]["fileData"]["mimeType"], "audio/ogg");
        assert_eq!(parse_offset(&json!("12.5s")), 12.5);
    }

    #[test]
    fn follows_continuation_and_retries_empty() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        let calls = Arc::new(AtomicUsize::new(0));
        let tokens = Arc::new(Mutex::new(Vec::<String>::new()));
        let (c2, t2) = (calls.clone(), tokens.clone());
        let base = crate::testutil::serve(Arc::new(move |_path: &str, body: &str| {
            let v: Value = serde_json::from_str(body).unwrap();
            let n = c2.fetch_add(1, Ordering::SeqCst);
            t2.lock().unwrap().push(v["continuationToken"].as_str().unwrap_or("").to_string());
            let r = match n {
                // порожня відповідь без продовження: клієнт має повторити запит
                0 => json!({"candidates": [{"content": {"parts": []}, "finishReason": "STOP"}]}),
                // довга генерація: думки без тексту, потім частина тексту, потім кінець
                1 => json!({"candidates": [{"content": {"parts": [{"text": "plan", "thought": true}]}, "finishReason": "CONTINUATION", "continuationToken": "t1"}],
                            "usageMetadata": {"promptTokenCount": 5, "thoughtsTokenCount": 100}}),
                2 => json!({"candidates": [{"content": {"parts": [{"text": "[0] Привіт "}]}, "finishReason": "CONTINUATION", "continuationToken": "t2"}]}),
                _ => json!({"candidates": [{"content": {"parts": [{"text": "світ"}]}, "finishReason": "STOP"}], "usageMetadata": {"candidatesTokenCount": 3}}),
            };
            (200, r.to_string())
        }));
        let c = Client::with_base("k", &base);
        let out = c.generate("m", "", "hi", false, "").unwrap();
        assert_eq!(out.text, "[0] Привіт світ");
        assert_eq!((out.tokens_in, out.tokens_out), (5, 103));
        assert_eq!(*tokens.lock().unwrap(), vec!["", "", "t1", "t2"]);
        assert_eq!(calls.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn malformed_tool_call_retries_without_tools() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<bool>::new()));
        let seen2 = seen.clone();
        let base = crate::testutil::serve(std::sync::Arc::new(move |_: &str, body: &str| {
            let v: Value = serde_json::from_str(body).unwrap_or_default();
            let had_tools = v.get("tools").is_some();
            seen2.lock().unwrap().push(had_tools);
            if had_tools {
                (200, json!({"candidates": [{"finishReason": "MALFORMED_FUNCTION_CALL"}]}).to_string())
            } else {
                (200, json!({"candidates": [{"content": {"parts": [{"text": "ok"}]}, "finishReason": "STOP"}]}).to_string())
            }
        }));
        let out = Client::with_base("k", &base).generate("m", "", "hi", true, "").unwrap();
        assert_eq!(out.text, "ok");
        assert_eq!(*seen.lock().unwrap(), vec![true, false]);
    }

    #[test]
    fn blocked_response_is_not_retried() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let c2 = calls.clone();
        let base = crate::testutil::serve(std::sync::Arc::new(move |_: &str, _: &str| {
            c2.fetch_add(1, Ordering::SeqCst);
            (200, json!({"candidates": [{"finishReason": "SAFETY"}]}).to_string())
        }));
        let e = Client::with_base("k", &base).generate("m", "", "hi", false, "").unwrap_err();
        assert!(e.message.contains("SAFETY"), "{e}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
