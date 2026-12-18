//! Живе розпізнавання записуваної наради: репліки з'являються під час розмови, а не після запису.
//!
//! Два рушії:
//! * Gemini Transcribe Live (Gemini Live API, WebSocket): проміжний текст під час мовлення
//!   (`interimInputTranscription`) і остаточний наприкінці фрази (`inputTranscription`). Одне з'єднання
//!   живе до 10 хв, тому сесія продовжується через session resumption (handle з `sessionResumptionUpdate`).
//!   Розділення мовців у живому режимі немає, тож кожен канал (співрозмовники, я) має своє з'єднання.
//! * Whisper на цьому комп'ютері: модель не потокова, тому звук ріжеться на фрази за паузами
//!   (енергетичний детектор голосу), і кожна фраза розпізнається, щойно закінчилась.

use crate::audio::AudioChunk;
use crate::gemini::{self, Endpoint};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

/// Моделі живого розпізнавання за порядком спроби: нова назва (Gemini Transcribe Live 1) і попередня.
pub const LIVE_MODELS: &[&str] = &["gemini-transcribe-live-1", "gemini-3.5-transcribe-live"];
const RATE: f64 = 16_000.0;
/// З'єднання оновлюється трохи раніше за 10-хвилинну межу.
const CONN_MAX: Duration = Duration::from_secs(9 * 60 + 30);

#[derive(Clone, Debug, PartialEq)]
pub enum Kind { Partial, Final }

#[derive(Clone, Debug)]
pub struct Event {
    /// 0 співрозмовники, 1 я
    pub ch: usize,
    pub kind: Kind,
    pub text: String,
    /// секунди від початку запису
    pub start: f64,
    pub end: f64,
    pub lang: String,
}

pub type OnEvent = Arc<dyn Fn(Event) + Send + Sync>;
pub type OnStatus = Arc<dyn Fn(String, gemini::Level) + Send + Sync>;

/// Те, що отримує звук обох каналів.
pub trait Feeder: Send + Sync {
    fn feed(&self, ch: usize, c: &AudioChunk);
    /// Зупинка: дочекатися останніх фраз (до кількох секунд) і закрити все.
    fn finish(&self);
}

// ================================================================== Gemini Transcribe Live

/// Словник для зміщення розпізнавання (customVocabulary): свої терміни й автоглосарій. Версія росте при зміні,
/// і живі сесії Gemini перепідключаються з новим словником у паузі між фразами.
static VOCAB: std::sync::Mutex<(u64, Vec<String>)> = std::sync::Mutex::new((0, Vec::new()));

/// Найкраще працює до 100 термінів (документація Gemini Live Transcription), більше не передаємо.
pub const VOCAB_MAX: usize = 100;

/// Найменший проміжок між перепідключеннями через новий словник.
const VOCAB_GAP: Duration = Duration::from_secs(45);

/// Розбити текст термінів (коми, крапки з комою, рядки) на перелік без повторів.
pub fn split_terms(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in text.split([',', ';', '\n']) {
        let t = t.trim().trim_matches(|c: char| c == '.' || c == '"' || c == '«' || c == '»').trim();
        if t.is_empty() || t.chars().count() > 60 || t.contains(':') { continue; }
        if !out.iter().any(|x| x.eq_ignore_ascii_case(t)) { out.push(t.to_string()); }
    }
    out
}

/// Оновити словник; повертає true, якщо він змінився.
pub fn set_vocabulary(mut terms: Vec<String>) -> bool {
    terms.truncate(VOCAB_MAX);
    let mut v = VOCAB.lock().unwrap();
    if v.1 == terms { return false; }
    v.0 += 1;
    v.1 = terms;
    true
}

pub fn vocabulary() -> (u64, Vec<String>) {
    VOCAB.lock().unwrap().clone()
}

pub fn setup_message(model_path: &str, langs: &[String], vocab: &[String], handle: Option<&str>) -> String {
    let mut tr = json!({"languageCodes": langs});
    if !vocab.is_empty() { tr["customVocabulary"] = json!(vocab); }
    json!({"setup": {
        "model": model_path,
        "generationConfig": {"responseModalities": ["TEXT"]},
        "inputAudioTranscription": tr,
        "sessionResumption": match handle { Some(h) => json!({"handle": h}), None => json!({}) },
    }}).to_string()
}

#[derive(Debug, Default, PartialEq)]
pub struct Msg {
    pub setup_complete: bool,
    pub interim: Option<String>,
    pub finalized: Option<String>,
    pub lang: Option<String>,
    pub handle: Option<String>,
    pub go_away: bool,
    pub error: Option<String>,
}

fn get<'a>(v: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    v.get(camel).or_else(|| v.get(snake))
}

pub fn parse(raw: &[u8]) -> Msg {
    let Ok(v) = serde_json::from_slice::<Value>(raw) else { return Msg::default() };
    let mut m = Msg { setup_complete: get(&v, "setupComplete", "setup_complete").is_some(), ..Default::default() };
    if let Some(sc) = get(&v, "serverContent", "server_content") {
        if let Some(t) = get(sc, "interimInputTranscription", "interim_input_transcription") {
            m.interim = t.get("text").and_then(|x| x.as_str()).map(|s| s.to_string());
        }
        if let Some(t) = get(sc, "inputTranscription", "input_transcription") {
            m.finalized = t.get("text").and_then(|x| x.as_str()).map(|s| s.to_string());
            m.lang = get(t, "languageCode", "language_code").and_then(|x| x.as_str()).map(|s| s.to_string());
        }
    }
    if let Some(u) = get(&v, "sessionResumptionUpdate", "session_resumption_update") {
        if u.get("resumable").and_then(|x| x.as_bool()).unwrap_or(false) {
            m.handle = get(u, "newHandle", "new_handle").and_then(|x| x.as_str()).map(|s| s.to_string());
        }
    }
    m.go_away = get(&v, "goAway", "go_away").is_some();
    m.error = v.get("error").map(|e| e.to_string());
    m
}

/// Канал Gemini: черга звуку для потоку з'єднання.
struct GChan {
    tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
}

pub struct GeminiLive {
    chans: Vec<GChan>,
    stop: Arc<AtomicBool>,
    rt: Mutex<Option<tokio::runtime::Runtime>>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl GeminiLive {
    /// `endpoint(model)` будує адресу й заголовки для заданої моделі (ключ API або Vertex).
    pub fn start(endpoint: Arc<dyn Fn(&str) -> Result<Endpoint, String> + Send + Sync>, langs: Vec<String>, t0: Instant,
                 on: OnEvent, status: OnStatus) -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let mut chans = Vec::new();
        let mut tasks = Vec::new();
        for ch in 0..2 {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
            chans.push(GChan { tx });
            let (ep, langs, on, status, stop) = (endpoint.clone(), langs.clone(), on.clone(), status.clone(), stop.clone());
            tasks.push(rt.spawn(channel_loop(ch, ep, langs, t0, rx, on, status, stop)));
        }
        Ok(Self { chans, stop, rt: Mutex::new(Some(rt)), tasks: Mutex::new(tasks) })
    }
}

impl Feeder for GeminiLive {
    fn feed(&self, ch: usize, c: &AudioChunk) {
        if let Some(g) = self.chans.get(ch) {
            // хвилина живого розпізнавання: PCM16 моно 16 кГц = 32 000 байт на секунду
            crate::costs::add(c.pcm.len() as f64 / 32000.0 / 60.0 * crate::costs::live_per_min(LIVE_MODELS[0]));
            let _ = g.tx.send(c.pcm.clone());
        }
    }

    fn finish(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let tasks: Vec<_> = self.tasks.lock().unwrap().drain(..).collect();
        if let Some(rt) = self.rt.lock().unwrap().take() {
            rt.block_on(async {
                for t in tasks {
                    let _ = tokio::time::timeout(Duration::from_secs(6), t).await;
                }
            });
            rt.shutdown_timeout(Duration::from_secs(1));
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn channel_loop(ch: usize, endpoint: Arc<dyn Fn(&str) -> Result<Endpoint, String> + Send + Sync>, langs: Vec<String>,
                      t0: Instant, mut rx: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>, on: OnEvent, status: OnStatus,
                      stop: Arc<AtomicBool>) {
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut model_idx = 0usize;
    let mut handle: Option<String> = None;
    // моделі з каталогу (оновлюється без нової версії), далі вбудовані як запасні
    let mut models = crate::catalog::ids("live_transcribe");
    for m in LIVE_MODELS {
        if !models.iter().any(|x| x == m) {
            models.push(m.to_string());
        }
    }
    let mut pending: Vec<Vec<u8>> = Vec::new(); // звук, що прийшов, поки з'єднання не готове
    let mut utt_start: Option<f64> = None;
    let mut failures = 0u32;
    // словник: якщо модель його не прийняла, далі працюємо без нього
    let mut vocab_ok = true;
    let now = |t0: Instant| t0.elapsed().as_secs_f64();
    'outer: loop {
        if stop.load(Ordering::Relaxed) && pending.is_empty() {
            break;
        }
        let model = models[model_idx.min(models.len() - 1)].as_str();
        let ep = match endpoint(model) {
            Ok(e) => e,
            Err(e) => {
                status(crate::i18n::tf("live.failed", &[&e]), gemini::Level::Error);
                break;
            }
        };
        let mut req = match ep.url.as_str().into_client_request() {
            Ok(r) => r,
            Err(e) => {
                status(crate::i18n::tf("live.failed", &[&e.to_string()]), gemini::Level::Error);
                break;
            }
        };
        for (k, v) in &ep.headers {
            if let (Ok(name), Ok(val)) = (k.parse::<tokio_tungstenite::tungstenite::http::HeaderName>(), HeaderValue::from_str(v)) {
                req.headers_mut().insert(name, val);
            }
        }
        let opened = tokio::time::timeout(Duration::from_secs(25), tokio_tungstenite::connect_async(req)).await;
        let ws = match opened {
            Ok(Ok((ws, _))) => ws,
            Ok(Err(e)) => {
                failures += 1;
                log::warn!("live[{ch}]: connect: {e}");
                if failures > 5 {
                    status(crate::i18n::tf("live.failed", &[&e.to_string()]), gemini::Level::Error);
                    break;
                }
                drain(&mut rx, &mut pending);
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
            Err(_) => {
                failures += 1;
                drain(&mut rx, &mut pending);
                continue;
            }
        };
        let (mut sink, mut stream) = ws.split();
        let (vocab_ver, words) = vocabulary();
        let words = if vocab_ok { words } else { Vec::new() };
        let sent_vocab = !words.is_empty();
        let setup = setup_message(&ep.model_path, &langs, &words, handle.as_deref());
        if sink.send(Message::Text(setup)).await.is_err() {
            failures += 1;
            continue;
        }
        // чекаємо setupComplete; невідома модель: пробуємо наступну назву
        let ready = tokio::time::timeout(Duration::from_secs(20), async {
            while let Some(m) = stream.next().await {
                match m {
                    Ok(Message::Text(s)) => {
                        let p = parse(s.as_bytes());
                        if p.setup_complete { return Ok(()); }
                        if let Some(e) = p.error { return Err(e); }
                    }
                    Ok(Message::Binary(b)) => {
                        let p = parse(&b);
                        if p.setup_complete { return Ok(()); }
                        if let Some(e) = p.error { return Err(e); }
                    }
                    Ok(Message::Close(f)) => return Err(f.map(|f| format!("close {}: {}", u16::from(f.code), f.reason)).unwrap_or_default()),
                    Ok(_) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            Err("closed".to_string())
        }).await;
        match ready {
            Ok(Ok(())) => {
                failures = 0;
                if ch == 0 && handle.is_none() {
                    status(crate::i18n::tf("live.on", &[&model]), gemini::Level::Ok);
                }
            }
            Ok(Err(e)) => {
                log::warn!("live[{ch}] {model}: {e}");
                if sent_vocab && gemini::classify(&e) == gemini::ErrKind::Fatal {
                    // модель не приймає словник: далі без нього
                    vocab_ok = false;
                    handle = None;
                    if ch == 0 { status(crate::i18n::t("live.vocab_off").to_string(), gemini::Level::Warn); }
                    continue;
                }
                if gemini::classify(&e) == gemini::ErrKind::Fatal && (e.to_lowercase().contains("not found") || e.contains("1008"))
                    && model_idx + 1 < models.len() {
                    model_idx += 1;
                    handle = None;
                    continue;
                }
                failures += 1;
                if gemini::classify(&e) != gemini::ErrKind::Transient || failures > 5 {
                    status(crate::i18n::tf("live.failed", &[&e]), gemini::Level::Error);
                    break;
                }
                drain(&mut rx, &mut pending);
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
            Err(_) => {
                failures += 1;
                drain(&mut rx, &mut pending);
                continue;
            }
        }
        // спершу звук, що накопичився за час підключення
        for pcm in pending.drain(..) {
            let m = json!({"realtimeInput": {"audio": {"data": b64.encode(&pcm), "mimeType": "audio/pcm;rate=16000"}}}).to_string();
            if sink.send(Message::Text(m)).await.is_err() {
                continue 'outer;
            }
        }
        let opened_at = Instant::now();
        let mut ending = false;
        let mut end_deadline: Option<Instant> = None;
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        // перехід на новий словник: кінець потоку звуку, дочекатися останньої фрази, тоді перепідключитися;
        // звук тим часом чекає в черзі каналу й піде в нову сесію
        let mut vocab_drain: Option<Instant> = None;
        loop {
            tokio::select! {
                a = rx.recv(), if !ending && vocab_drain.is_none() => {
                    match a {
                        Some(pcm) => {
                            let m = json!({"realtimeInput": {"audio": {"data": b64.encode(&pcm), "mimeType": "audio/pcm;rate=16000"}}}).to_string();
                            if sink.send(Message::Text(m)).await.is_err() { continue 'outer; }
                        }
                        None => { ending = true; }
                    }
                }
                m = stream.next() => {
                    let raw = match m {
                        Some(Ok(Message::Text(s))) => s.into_bytes(),
                        Some(Ok(Message::Binary(b))) => b,
                        Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                            if stop.load(Ordering::Relaxed) { break 'outer; }
                            continue 'outer;
                        }
                        Some(Ok(_)) => continue,
                    };
                    let p = parse(&raw);
                    if let Some(h) = p.handle { handle = Some(h); }
                    if let Some(t) = p.interim.filter(|t| !t.trim().is_empty()) {
                        let s = *utt_start.get_or_insert_with(|| (now(t0) - 1.0).max(0.0));
                        on(Event { ch, kind: Kind::Partial, text: t.trim().to_string(), start: s, end: now(t0), lang: String::new() });
                    }
                    let got_final = p.finalized.is_some();
                    if let Some(t) = p.finalized {
                        let s = utt_start.take().unwrap_or_else(|| (now(t0) - 2.0).max(0.0));
                        if !t.trim().is_empty() {
                            on(Event { ch, kind: Kind::Final, text: t.trim().to_string(), start: s, end: now(t0),
                                       lang: p.lang.unwrap_or_default() });
                        } else {
                            on(Event { ch, kind: Kind::Partial, text: String::new(), start: s, end: now(t0), lang: String::new() });
                        }
                    }
                    if got_final && vocab_drain.is_some() && utt_start.is_none() {
                        let _ = sink.send(Message::Close(None)).await;
                        continue 'outer;
                    }
                    if let Some(e) = p.error {
                        log::warn!("live[{ch}]: {e}");
                        continue 'outer;
                    }
                    if p.go_away {
                        continue 'outer; // продовжуємо з handle
                    }
                }
                _ = tick.tick() => {
                    if stop.load(Ordering::Relaxed) && !ending {
                        ending = true;
                    }
                    if ending && end_deadline.is_none() {
                        drain(&mut rx, &mut pending);
                        for pcm in pending.drain(..) {
                            let m = json!({"realtimeInput": {"audio": {"data": b64.encode(&pcm), "mimeType": "audio/pcm;rate=16000"}}}).to_string();
                            let _ = sink.send(Message::Text(m)).await;
                        }
                        let _ = sink.send(Message::Text(json!({"realtimeInput": {"audioStreamEnd": true}}).to_string())).await;
                        end_deadline = Some(Instant::now() + Duration::from_secs(5));
                    }
                    if end_deadline.is_some_and(|d| Instant::now() > d) {
                        let _ = sink.send(Message::Close(None)).await;
                        break 'outer;
                    }
                    if vocab_drain.is_some_and(|d| d.elapsed() > Duration::from_secs(3)) {
                        let _ = sink.send(Message::Close(None)).await;
                        continue 'outer;
                    }
                    // новий словник: не частіше ніж раз на VOCAB_GAP, у паузі між фразами
                    if vocab_ok && !ending && vocab_drain.is_none() && utt_start.is_none() && opened_at.elapsed() > VOCAB_GAP
                        && vocabulary().0 != vocab_ver {
                        if ch == 0 {
                            status(crate::i18n::tf("live.vocab_new", &[&vocabulary().1.len().to_string()]), gemini::Level::Ok);
                        }
                        handle = None;
                        let _ = sink.send(Message::Text(json!({"realtimeInput": {"audioStreamEnd": true}}).to_string())).await;
                        vocab_drain = Some(Instant::now());
                    }
                    if !ending && opened_at.elapsed() > CONN_MAX && handle.is_some() {
                        let _ = sink.send(Message::Close(None)).await;
                        continue 'outer;
                    }
                }
            }
        }
    }
    // незавершена фраза
    if utt_start.is_some() {
        on(Event { ch, kind: Kind::Partial, text: String::new(), start: 0.0, end: 0.0, lang: String::new() });
    }
}

fn drain(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>, pending: &mut Vec<Vec<u8>>) {
    while let Ok(p) = rx.try_recv() {
        pending.push(p);
    }
    // не більше ~60 с звуку в черзі на час перепідключення
    let keep = 600;
    if pending.len() > keep {
        let cut = pending.len() - keep;
        pending.drain(..cut);
    }
}

// ================================================================== Whisper за фразами

/// Нарізка звуку на фрази за паузами.
pub struct Segmenter {
    buf: Vec<f32>,
    start: f64,
    pos: f64,
    silence: f64,
    in_speech: bool,
    preroll: Vec<f32>,
    pub threshold_db: f32,
}

pub struct Phrase {
    pub start: f64,
    pub end: f64,
    pub pcm: Vec<f32>,
}

impl Default for Segmenter {
    fn default() -> Self {
        Self { buf: vec![], start: 0.0, pos: 0.0, silence: 0.0, in_speech: false, preroll: vec![], threshold_db: -45.0 }
    }
}

impl Segmenter {
    const PAUSE: f64 = 0.7;
    const MIN: f64 = 0.6;
    const MAX: f64 = 15.0;
    const PREROLL: usize = 4800; // 0,3 с

    /// Додає шматок звуку (`at`: його кінець від початку запису, с); повертає фразу, якщо вона закінчилась.
    pub fn push(&mut self, pcm16: &[u8], level_db: f32, at: f64) -> Option<Phrase> {
        let x: Vec<f32> = pcm16.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
        let dur = x.len() as f64 / RATE;
        self.pos = at;
        let voiced = level_db > self.threshold_db;
        if !self.in_speech {
            if voiced {
                self.in_speech = true;
                self.silence = 0.0;
                self.start = (at - dur - self.preroll.len() as f64 / RATE).max(0.0);
                self.buf = std::mem::take(&mut self.preroll);
                self.buf.extend_from_slice(&x);
            } else {
                self.preroll.extend_from_slice(&x);
                if self.preroll.len() > Self::PREROLL {
                    let cut = self.preroll.len() - Self::PREROLL;
                    self.preroll.drain(..cut);
                }
            }
            return None;
        }
        self.buf.extend_from_slice(&x);
        self.silence = if voiced { 0.0 } else { self.silence + dur };
        let len = self.buf.len() as f64 / RATE;
        if (self.silence >= Self::PAUSE && len >= Self::MIN + Self::PAUSE) || len >= Self::MAX {
            return self.cut();
        }
        if self.silence >= Self::PAUSE {
            // надто коротко: шум, не фраза
            self.in_speech = false;
            self.buf.clear();
        }
        None
    }

    fn cut(&mut self) -> Option<Phrase> {
        self.in_speech = false;
        let pcm = std::mem::take(&mut self.buf);
        let end = self.pos;
        Some(Phrase { start: self.start, end, pcm })
    }

    /// Хвіст наприкінці запису.
    pub fn flush(&mut self) -> Option<Phrase> {
        let len = self.buf.len() as f64 / RATE;
        if self.in_speech && len >= Self::MIN { self.cut() } else { None }
    }

    pub fn speaking(&self) -> bool {
        self.in_speech
    }
}

/// Підказка для живого Whisper, яку можна оновлювати на льоту (терміни з автоглосарія рецензента).
static LIVE_PROMPT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn set_live_prompt(p: &str) {
    // Whisper бере в підказку лише кількасот токенів: тримаємо коротко
    *LIVE_PROMPT.lock().unwrap() = p.chars().take(600).collect();
}

fn live_prompt(base: &str) -> String {
    let extra = LIVE_PROMPT.lock().unwrap().clone();
    if extra.is_empty() { base.to_string() } else if base.is_empty() { extra } else { format!("{base} {extra}") }
}

pub struct WhisperLive {
    seg: Mutex<[Segmenter; 2]>,
    tx: Mutex<Option<std::sync::mpsc::Sender<(usize, Phrase)>>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    on: OnEvent,
    t0: Instant,
    cancel: Arc<AtomicBool>,
}

impl WhisperLive {
    pub fn start(model: std::path::PathBuf, lang: Option<String>, prompt: String, t0: Instant, on: OnEvent, status: OnStatus)
                 -> Result<Self, String> {
        if !model.is_file() {
            return Err(crate::i18n::tf("whisper.no_model", &[&model.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()]));
        }
        let (tx, rx) = std::sync::mpsc::channel::<(usize, Phrase)>();
        let cancel = Arc::new(AtomicBool::new(false));
        let (on2, c2) = (on.clone(), cancel.clone());
        let worker = std::thread::Builder::new().name("whisper-live".into()).spawn(move || {
            let session = match crate::whisper::Session::load(&model) {
                Ok(s) => s,
                Err(e) => {
                    status(crate::i18n::tf("live.failed", &[&e]), gemini::Level::Error);
                    return;
                }
            };
            status(crate::i18n::tf("live.on", &[&model.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()]), gemini::Level::Ok);
            let mut warned = false;
            while let Ok((ch, ph)) = rx.recv() {
                let t_wait = t0.elapsed().as_secs_f64() - ph.end;
                if t_wait > 30.0 && !warned {
                    warned = true;
                    status(crate::i18n::t("live.lagging").into(), gemini::Level::Warn);
                }
                let prompt = live_prompt(&prompt);
                match session.run(&ph.pcm, lang.as_deref(), &prompt, true, &|_| {}, &c2) {
                    Ok((segs, code)) => {
                        let text = segs.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
                        on2(Event { ch, kind: Kind::Partial, text: String::new(), start: ph.start, end: ph.end, lang: String::new() });
                        if !text.trim().is_empty() {
                            on2(Event { ch, kind: Kind::Final, text: text.trim().to_string(), start: ph.start, end: ph.end, lang: code });
                        }
                    }
                    Err(e) => log::warn!("whisper-live: {e}"),
                }
            }
        }).map_err(|e| e.to_string())?;
        Ok(Self { seg: Mutex::new([Segmenter::default(), Segmenter::default()]), tx: Mutex::new(Some(tx)),
                  worker: Mutex::new(Some(worker)), on, t0, cancel })
    }
}

impl Feeder for WhisperLive {
    fn feed(&self, ch: usize, c: &AudioChunk) {
        let at = c.t.saturating_duration_since(self.t0).as_secs_f64();
        let mut seg = self.seg.lock().unwrap();
        let was = seg[ch].speaking();
        let out = seg[ch].push(&c.pcm, c.level_db, at);
        if !was && seg[ch].speaking() {
            (self.on)(Event { ch, kind: Kind::Partial, text: "…".into(), start: at, end: at, lang: String::new() });
        }
        if let Some(ph) = out {
            if let Some(tx) = self.tx.lock().unwrap().as_ref() {
                let _ = tx.send((ch, ph));
            }
        }
    }

    fn finish(&self) {
        {
            let mut seg = self.seg.lock().unwrap();
            let tx = self.tx.lock().unwrap();
            for (ch, s) in seg.iter_mut().enumerate() {
                if let (Some(ph), Some(tx)) = (s.flush(), tx.as_ref()) {
                    let _ = tx.send((ch, ph));
                }
            }
        }
        self.tx.lock().unwrap().take();
        if let Some(w) = self.worker.lock().unwrap().take() {
            // чергу дорозпізнаємо у фоні не довше 2 хв, щоб зупинка не зависала
            let cancel = self.cancel.clone();
            let deadline = Instant::now() + Duration::from_secs(120);
            while !w.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            cancel.store(true, Ordering::Relaxed);
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(secs: f64, amp: i16) -> Vec<u8> {
        let n = (secs * RATE) as usize;
        (0..n).flat_map(|i| (if i % 2 == 0 { amp } else { -amp }).to_le_bytes()).collect()
    }

    #[test]
    fn segmenter_cuts_on_pause_and_skips_clicks() {
        let mut s = Segmenter::default();
        let mut t = 0.0;
        let mut out = vec![];
        let step = |s: &mut Segmenter, secs: f64, db: f32, t: &mut f64| {
            *t += secs;
            s.push(&pcm(secs, if db > -45.0 { 3000 } else { 0 }), db, *t)
        };
        for _ in 0..10 { assert!(step(&mut s, 0.1, -60.0, &mut t).is_none()); } // тиша 1 с
        assert!(step(&mut s, 0.1, -20.0, &mut t).is_none()); // клацання 0,1 с
        for _ in 0..8 { assert!(step(&mut s, 0.1, -60.0, &mut t).is_none()); } // не фраза
        assert!(!s.speaking());
        for _ in 0..20 { if let Some(p) = step(&mut s, 0.1, -20.0, &mut t) { out.push(p); } } // мовлення 2 с
        for _ in 0..8 { if let Some(p) = step(&mut s, 0.1, -60.0, &mut t) { out.push(p); } } // пауза
        assert_eq!(out.len(), 1);
        let p = &out[0];
        assert!((p.start - 1.6).abs() < 0.35, "start {}", p.start);
        assert!(p.pcm.len() as f64 / RATE >= 2.0);
    }

    #[test]
    fn segmenter_splits_long_speech() {
        let mut s = Segmenter::default();
        let mut n = 0;
        for i in 0..400 {
            if s.push(&pcm(0.1, 3000), -20.0, (i + 1) as f64 * 0.1).is_some() { n += 1; }
        }
        assert_eq!(n, 2); // 40 с мовлення без пауз → дві частини по 15 с, хвіст у буфері
        assert!(s.flush().is_some());
    }

    #[test]
    fn parses_interim_final_and_resumption() {
        let m = parse(br#"{"serverContent":{"interimInputTranscription":{"text":"hel"}}}"#);
        assert_eq!(m.interim.as_deref(), Some("hel"));
        let m = parse(br#"{"server_content":{"input_transcription":{"text":"hello","language_code":"en-US"}}}"#);
        assert_eq!((m.finalized.as_deref(), m.lang.as_deref()), (Some("hello"), Some("en-US")));
        let m = parse(br#"{"sessionResumptionUpdate":{"newHandle":"h1","resumable":true}}"#);
        assert_eq!(m.handle.as_deref(), Some("h1"));
        assert!(parse(br#"{"goAway":{"timeLeft":"5s"}}"#).go_away);
        assert!(parse(br#"{"setupComplete":{}}"#).setup_complete);
    }

    /// Наскрізно з підставним сервером Live API: перша назва моделі невідома (перехід на запасну),
    /// проміжний і остаточний текст, продовження сесії з handle після goAway, завершення audioStreamEnd.
    #[test]
    fn gemini_live_against_fake_server() {
        use std::sync::atomic::AtomicUsize;
        use tokio::net::TcpListener;
        let rt = tokio::runtime::Runtime::new().unwrap();
        let setups = Arc::new(Mutex::new(Vec::<Value>::new()));
        let s2 = setups.clone();
        let addr = rt.block_on(async move {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = l.local_addr().unwrap();
            tokio::spawn(async move {
                while let Ok((tcp, _)) = l.accept().await {
                    let setups = s2.clone();
                    tokio::spawn(async move {
                        let ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
                        let (mut tx, mut rx) = ws.split();
                        let Some(Ok(Message::Text(setup))) = rx.next().await else { return };
                        let v: Value = serde_json::from_str(&setup).unwrap();
                        let model = v["setup"]["model"].as_str().unwrap_or("").to_string();
                        setups.lock().unwrap().push(v.clone());
                        if model.contains("transcribe-live-1") {
                            let _ = tx.send(Message::Close(Some(tokio_tungstenite::tungstenite::protocol::CloseFrame {
                                code: 1008u16.into(), reason: "models/x is not found for API version v1beta".into() }))).await;
                            return;
                        }
                        let resumed = v["setup"]["sessionResumption"].get("handle").is_some();
                        tx.send(Message::Text(r#"{"setupComplete":{}}"#.into())).await.unwrap();
                        let n = AtomicUsize::new(0);
                        while let Some(Ok(Message::Text(m))) = rx.next().await {
                            if m.contains("audioStreamEnd") {
                                let _ = tx.send(Message::Text(r#"{"serverContent":{"inputTranscription":{"text":"tail"}}}"#.into())).await;
                                let _ = tx.send(Message::Close(None)).await;
                                return;
                            }
                            let k = n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                            if k == 3 && !resumed {
                                tx.send(Message::Text(r#"{"serverContent":{"interimInputTranscription":{"text":"hel"}}}"#.into())).await.unwrap();
                                tx.send(Message::Text(r#"{"serverContent":{"inputTranscription":{"text":"hello","languageCode":"en-US"}}}"#.into())).await.unwrap();
                                tx.send(Message::Text(r#"{"sessionResumptionUpdate":{"newHandle":"H1","resumable":true}}"#.into())).await.unwrap();
                                tx.send(Message::Text(r#"{"goAway":{"timeLeft":"1s"}}"#.into())).await.unwrap();
                            }
                            if k == 3 && resumed {
                                tx.send(Message::Text(r#"{"serverContent":{"inputTranscription":{"text":"again"}}}"#.into())).await.unwrap();
                            }
                        }
                    });
                }
            });
            addr
        });
        let url = format!("ws://{addr}/");
        let ep: Arc<dyn Fn(&str) -> Result<Endpoint, String> + Send + Sync> = Arc::new(move |m: &str| {
            Ok(Endpoint { url: url.clone(), model_path: format!("models/{m}"), headers: vec![], label: "fake".into() })
        });
        let events = Arc::new(Mutex::new(Vec::<Event>::new()));
        let e2 = events.clone();
        let on: OnEvent = Arc::new(move |e| e2.lock().unwrap().push(e));
        let status: OnStatus = Arc::new(|m, _| println!("status: {m}"));
        let t0 = Instant::now();
        let g = GeminiLive::start(ep, vec!["en-US".into()], t0, on, status).unwrap();
        let chunk = AudioChunk { pcm: vec![0u8; 3200], level_db: -20.0, t: Instant::now() };
        for _ in 0..30 {
            g.feed(0, &chunk);
            std::thread::sleep(Duration::from_millis(50));
        }
        g.finish();
        let ev = events.lock().unwrap().clone();
        let finals: Vec<String> = ev.iter().filter(|e| e.kind == Kind::Final && e.ch == 0).map(|e| e.text.clone()).collect();
        assert!(ev.iter().any(|e| e.kind == Kind::Partial && e.text == "hel"), "{ev:?}");
        assert_eq!(finals, ["hello", "again", "tail"], "{ev:?}");
        assert_eq!(ev.iter().find(|e| e.text == "hello").unwrap().lang, "en-US");
        let st = setups.lock().unwrap();
        // канал 0: невідома нова назва → запасна; після goAway продовження з handle H1
        let ch_models: Vec<String> = st.iter().map(|v| v["setup"]["model"].as_str().unwrap().to_string()).collect();
        assert!(ch_models.iter().any(|m| m.ends_with("gemini-3.5-transcribe-live")));
        assert!(st.iter().any(|v| v["setup"]["sessionResumption"]["handle"] == "H1"));
        rt.shutdown_background();
    }

    #[test]
    fn setup_is_text_only_with_transcription() {
        let v: Value = serde_json::from_str(&setup_message("models/gemini-transcribe-live-1", &["uk-UA".into()], &[], Some("h"))).unwrap();
        assert!(v["setup"]["inputAudioTranscription"].get("customVocabulary").is_none());
        let w: Value = serde_json::from_str(&setup_message("m", &[], &["Sentinel-2".into()], None)).unwrap();
        assert_eq!(w["setup"]["inputAudioTranscription"]["customVocabulary"][0], "Sentinel-2");
        assert_eq!(split_terms("Тема / topic: астрономія\nХаббл, червоне зміщення; Хаббл\n"), vec!["Хаббл", "червоне зміщення"]);
        assert_eq!(v["setup"]["generationConfig"]["responseModalities"][0], "TEXT");
        assert_eq!(v["setup"]["inputAudioTranscription"]["languageCodes"][0], "uk-UA");
        assert_eq!(v["setup"]["sessionResumption"]["handle"], "h");
    }
}
