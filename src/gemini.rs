//! Gemini Live Translate через WebSocket (Gemini API або Google Cloud Agent Platform / Vertex AI).
//!
//! Обмеження сесій: одне з'єднання живе ~10 хв, перед розривом сервер надсилає GoAway.
//! Стратегія overlap: нове з'єднання відкривається ДО закриття старого (у паузі після м'якого ліміту,
//! примусово після жорсткого ліміту або GoAway). Стратегія resume: session resumption handle.
//! Звук під час перепідключення буферизується й дописується після з'єднання.
use crate::audio::AudioChunk;
use crate::config::*;
use crate::i18n::{t, tf};
use crate::secrets::{Secrets, GEMINI_KEY, VERTEX_KEY};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
const CLOUD_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";

// ================================================================== події
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level { Info, Ok, Warn, Error }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ch { Src, Tgt }

pub enum EngineEvent {
    Status(String, Level),
    Log(String),
    Text(Ch, String),
    /// Мова, яку модель розпізнала у вхідному мовленні (inputTranscription.languageCode).
    Lang(String),
    Audio(Vec<u8>, u32),
}

#[derive(Default)]
pub struct StatsInner {
    pub sent_s: f64,
    pub recv_s: f64,
    pub reconnects: u32,
    pub conn_started: Option<Instant>,
    pub conn_label: String,
    pub last_voice: Option<Instant>,
    pub last_out_audio: Option<Instant>,
    pub buffer_s: f32,
    pub dropped_s: f32,
}

pub type Stats = Arc<Mutex<StatsInner>>;

#[derive(Debug)]
pub enum EngineError {
    Fatal(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { EngineError::Fatal(s) => write!(f, "{s}") }
    }
}

// ================================================================== endpoint і авторизація
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub url: String,
    pub model_path: String,
    pub headers: Vec<(String, String)>,
    pub label: String,
}

struct CachedToken {
    token: String,
    expires: Instant,
    project: String,
}

static TOKEN: Mutex<Option<(String, CachedToken)>> = Mutex::new(None);

fn adc_path() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("GOOGLE_APPLICATION_CREDENTIALS") {
        if !p.is_empty() {
            return Some(p.into());
        }
    }
    let p = dirs::config_dir()?.join("gcloud").join("application_default_credentials.json");
    p.exists().then_some(p)
}

fn b64url(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

fn token_from_service_account(v: &Value) -> Result<(String, u64), String> {
    use rsa::pkcs1v15::SigningKey;
    use rsa::pkcs8::DecodePrivateKey;
    use rsa::signature::{SignatureEncoding, Signer};
    let email = v["client_email"].as_str().ok_or("client_email")?;
    let pem = v["private_key"].as_str().ok_or("private_key")?;
    let token_uri = v["token_uri"].as_str().unwrap_or("https://oauth2.googleapis.com/token");
    let now = chrono::Utc::now().timestamp();
    let header = json!({"alg": "RS256", "typ": "JWT", "kid": v["private_key_id"].as_str().unwrap_or("")});
    let claims = json!({"iss": email, "scope": CLOUD_SCOPE, "aud": token_uri, "iat": now, "exp": now + 3600});
    let unsigned = format!("{}.{}", b64url(header.to_string().as_bytes()), b64url(claims.to_string().as_bytes()));
    let key = rsa::RsaPrivateKey::from_pkcs8_pem(pem).map_err(|e| format!("private_key: {e}"))?;
    let signer = SigningKey::<sha2::Sha256>::new(key);
    let sig = signer.sign(unsigned.as_bytes()).to_vec();
    let jwt = format!("{unsigned}.{}", b64url(&sig));
    let resp: Value = crate::net::agent().post(token_uri)
        .send_form(&[("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", &jwt)])
        .map_err(http_err)?
        .into_json().map_err(|e| e.to_string())?;
    let tok = resp["access_token"].as_str().ok_or_else(|| format!("немає access_token: {resp}"))?;
    Ok((tok.to_string(), resp["expires_in"].as_u64().unwrap_or(3600)))
}

fn token_from_authorized_user(v: &Value) -> Result<(String, u64), String> {
    let resp: Value = crate::net::agent().post("https://oauth2.googleapis.com/token")
        .send_form(&[
            ("grant_type", "refresh_token"),
            ("client_id", v["client_id"].as_str().unwrap_or("")),
            ("client_secret", v["client_secret"].as_str().unwrap_or("")),
            ("refresh_token", v["refresh_token"].as_str().unwrap_or("")),
        ])
        .map_err(http_err)?
        .into_json().map_err(|e| e.to_string())?;
    let tok = resp["access_token"].as_str().ok_or_else(|| format!("немає access_token: {resp}"))?;
    Ok((tok.to_string(), resp["expires_in"].as_u64().unwrap_or(3600)))
}

fn http_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, r) => format!("HTTP {code}: {}", r.into_string().unwrap_or_default()),
        other => other.to_string(),
    }
}

/// Токен OAuth для Agent Platform (кешується до закінчення строку). Повертає (токен, project_id з облікових даних).
fn cloud_token(s: &Settings) -> Result<(String, String), EngineError> {
    let (key, file): (String, std::path::PathBuf) = if s.backend == BACKEND_VERTEX_SA {
        let p = std::path::PathBuf::from(s.vertex_sa_file.trim());
        if s.vertex_sa_file.trim().is_empty() || !p.exists() {
            return Err(EngineError::Fatal(t("err.no_sa").into()));
        }
        (format!("sa:{}", p.display()), p)
    } else {
        let p = adc_path().ok_or_else(|| EngineError::Fatal(t("err.no_adc").into()))?;
        (format!("adc:{}", p.display()), p)
    };
    if let Some((k, c)) = TOKEN.lock().unwrap().as_ref() {
        if *k == key && c.expires > Instant::now() {
            return Ok((c.token.clone(), c.project.clone()));
        }
    }
    let txt = std::fs::read_to_string(&file).map_err(|e| EngineError::Fatal(format!("{}: {e}", file.display())))?;
    let v: Value = serde_json::from_str(&txt).map_err(|e| EngineError::Fatal(format!("JSON: {e}")))?;
    let kind = v["type"].as_str().unwrap_or("");
    let (tok, exp, project) = match kind {
        "service_account" => {
            let (t_, e) = token_from_service_account(&v).map_err(|e| EngineError::Fatal(format!("OAuth: {e}")))?;
            (t_, e, v["project_id"].as_str().unwrap_or("").to_string())
        }
        "authorized_user" => {
            let (t_, e) = token_from_authorized_user(&v).map_err(|e| EngineError::Fatal(format!("OAuth: {e}")))?;
            (t_, e, v["quota_project_id"].as_str().unwrap_or("").to_string())
        }
        other => return Err(EngineError::Fatal(format!("Непідтримуваний тип облікових даних: {other}"))),
    };
    crate::logging::register_secret(&tok);
    log::info!("Отримано OAuth-токен ({kind}), дійсний {exp} с");
    *TOKEN.lock().unwrap() = Some((key, CachedToken {
        token: tok.clone(), expires: Instant::now() + Duration::from_secs(exp.saturating_sub(120)), project: project.clone(),
    }));
    Ok((tok, project))
}

/// Адреса, модель і заголовки для вибраного способу підключення (блокуюча: може отримувати токен).
pub fn build_endpoint(s: &Settings, secrets: &Secrets) -> Result<Endpoint, EngineError> {
    let model = s.model.trim();
    match s.backend.as_str() {
        BACKEND_GEMINI_KEY => {
            let key = secrets.get(GEMINI_KEY);
            if key.is_empty() {
                return Err(EngineError::Fatal(t("err.no_key").into()));
            }
            let v = if s.api_version.is_empty() { "v1beta" } else { s.api_version.as_str() };
            Ok(Endpoint {
                url: format!("wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.{v}.GenerativeService.BidiGenerateContent"),
                model_path: format!("models/{model}"),
                headers: vec![("x-goog-api-key".into(), key)],
                label: format!("Gemini API {v}"),
            })
        }
        BACKEND_VERTEX_EXPRESS => {
            let key = secrets.get(VERTEX_KEY);
            if key.is_empty() {
                return Err(EngineError::Fatal(t("err.no_key").into()));
            }
            let v = if s.api_version.is_empty() { "v1beta1" } else { s.api_version.as_str() };
            Ok(Endpoint {
                url: format!("wss://aiplatform.googleapis.com/ws/google.cloud.aiplatform.{v}.LlmBidiService/BidiGenerateContent"),
                model_path: format!("publishers/google/models/{model}"),
                headers: vec![("x-goog-api-key".into(), key)],
                label: "Agent Platform express".into(),
            })
        }
        _ => {
            let (token, cred_project) = cloud_token(s)?;
            let project = if s.vertex_project.trim().is_empty() { cred_project } else { s.vertex_project.trim().to_string() };
            if project.is_empty() {
                return Err(EngineError::Fatal(t("err.no_project").into()));
            }
            let loc = if s.vertex_location.trim().is_empty() { "global" } else { s.vertex_location.trim() };
            let host = if loc == "global" { "aiplatform.googleapis.com".to_string() } else { format!("{loc}-aiplatform.googleapis.com") };
            let v = if s.api_version.is_empty() { "v1beta1" } else { s.api_version.as_str() };
            Ok(Endpoint {
                url: format!("wss://{host}/ws/google.cloud.aiplatform.{v}.LlmBidiService/BidiGenerateContent"),
                model_path: format!("projects/{project}/locations/{loc}/publishers/google/models/{model}"),
                headers: vec![("Authorization".into(), format!("Bearer {token}")), ("x-goog-user-project".into(), project.clone())],
                label: format!("Agent Platform {project}/{loc}"),
            })
        }
    }
}

// ================================================================== протокол
/// Необов'язкові частини setup, що впливають на сам переклад.
#[derive(Clone, Copy, Default)]
pub struct Guidance<'a> {
    /// systemInstruction: контекст, регістр, глосарій. Задається лише на старті сесії.
    pub instruction: Option<&'a str>,
    /// Готовий голос (speechConfig.voiceConfig.prebuiltVoiceConfig.voiceName); None = відтворення голосу мовця.
    pub voice: Option<&'a str>,
}

#[allow(clippy::too_many_arguments)]
pub fn setup_message(model_path: &str, target: &str, echo: bool, compression: bool, trigger_tokens: u64,
                     resumption: bool, handle: Option<&str>, guide: Guidance) -> String {
    let mut setup = json!({
        "model": model_path,
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "translationConfig": {"echoTargetLanguage": echo, "targetLanguageCode": target}
        },
        "inputAudioTranscription": {},
        "outputAudioTranscription": {}
    });
    if compression {
        let mut cw = json!({"slidingWindow": {}});
        if trigger_tokens > 0 {
            cw["triggerTokens"] = json!(trigger_tokens);
        }
        setup["contextWindowCompression"] = cw;
    }
    if resumption {
        setup["sessionResumption"] = match handle { Some(h) => json!({"handle": h}), None => json!({}) };
    }
    if let Some(text) = guide.instruction.filter(|t| !t.trim().is_empty()) {
        setup["systemInstruction"] = json!({"parts": [{"text": text}]});
    }
    if let Some(v) = guide.voice.filter(|v| !v.trim().is_empty()) {
        setup["generationConfig"]["speechConfig"] = json!({"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": v.trim()}}});
    }
    json!({"setup": setup}).to_string()
}

pub fn audio_message(pcm: &[u8]) -> String {
    json!({"realtimeInput": {"audio": {"data": B64.encode(pcm), "mimeType": "audio/pcm;rate=16000"}}}).to_string()
}

pub fn stream_end_message() -> String {
    json!({"realtimeInput": {"audioStreamEnd": true}}).to_string()
}

/// Базовий код мови: "uk-UA" → "uk", "EN" → "en".
pub fn base_lang(code: &str) -> String {
    code.trim().split(['-', '_']).next().unwrap_or("").to_ascii_lowercase()
}

/// Чи пишеться мова кирилицею (для здогадки, коли модель не назвала мову).
fn cyrillic_lang(l: &str) -> bool {
    matches!(l, "uk" | "ru" | "bg" | "sr" | "mk" | "be" | "kk" | "ky" | "mn" | "tg")
}

/// Мова фрагмента тексту з пари (a, b) за письмом; None, якщо обидві мови одного письма або тексту замало.
/// Кириличний текст із суто російськими чи сербськими літерами підписується «ru» чи «sr»: так видно,
/// що модель розпізнала мовлення не тією мовою.
pub fn guess_lang(text: &str, a: &str, b: &str) -> Option<String> {
    let (ca, cb) = (cyrillic_lang(a), cyrillic_lang(b));
    if ca == cb { return None; }
    let (mut cyr, mut lat) = (0usize, 0usize);
    let (mut ru, mut uk, mut sr) = (0usize, 0usize, 0usize);
    for ch in text.chars() {
        if ('\u{0400}'..='\u{04FF}').contains(&ch) {
            cyr += 1;
            match ch.to_lowercase().next().unwrap_or(ch) {
                'ы' | 'э' | 'ъ' | 'ё' => ru += 1,
                'і' | 'ї' | 'є' | 'ґ' => uk += 1,
                'ђ' | 'ћ' | 'џ' | 'љ' | 'њ' | 'ј' => sr += 1,
                _ => {}
            }
        } else if ch.is_ascii_alphabetic() { lat += 1 }
    }
    if cyr + lat < 3 { return None; }
    let is_cyr = cyr * 2 > cyr + lat;
    let cyr_lang = if ca { a } else { b };
    if is_cyr && cyr_lang == "uk" && uk == 0 {
        if sr > 0 { return Some("sr".into()); }
        // в українському тексті з 15+ літер майже завжди є і, ї або є
        if ru > 0 || cyr >= 15 { return Some("ru".into()); }
    }
    Some(if is_cyr == ca { a } else { b }.to_string())
}

fn get<'a>(v: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    v.get(camel).or_else(|| v.get(snake))
}

/// Розібране повідомлення сервера.
#[derive(Default, Debug)]
pub struct ServerMsg {
    pub setup_complete: bool,
    pub src_text: Option<String>,
    /// Розпізнана мова вхідного мовлення, базовий код (uk, en…).
    pub src_lang: Option<String>,
    pub tgt_text: Option<String>,
    pub audio: Vec<(Vec<u8>, u32)>,
    pub go_away: Option<String>,
    pub new_handle: Option<String>,
    pub usage: Option<Value>,
    pub error: Option<String>,
}

pub fn parse_server(raw: &[u8]) -> Result<ServerMsg, String> {
    let v: Value = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    let mut m = ServerMsg { setup_complete: get(&v, "setupComplete", "setup_complete").is_some(), ..Default::default() };
    if let Some(sc) = get(&v, "serverContent", "server_content") {
        if let Some(it) = get(sc, "inputTranscription", "input_transcription") {
            if let Some(tx) = it.get("text").and_then(|x| x.as_str()) {
                m.src_text = Some(tx.to_string());
            }
            m.src_lang = get(it, "languageCode", "language_code").and_then(|x| x.as_str()).map(base_lang).filter(|l| !l.is_empty());
        }
        if let Some(tx) = get(sc, "outputTranscription", "output_transcription").and_then(|x| x.get("text")).and_then(|x| x.as_str()) {
            m.tgt_text = Some(tx.to_string());
        }
        if let Some(parts) = get(sc, "modelTurn", "model_turn").and_then(|x| x.get("parts")).and_then(|x| x.as_array()) {
            for p in parts {
                if let Some(d) = get(p, "inlineData", "inline_data") {
                    let mime = get(d, "mimeType", "mime_type").and_then(|x| x.as_str()).unwrap_or("");
                    let rate = mime.split("rate=").nth(1).and_then(|r| r.split(';').next()).and_then(|r| r.parse().ok()).unwrap_or(24000);
                    if let Some(b) = d.get("data").and_then(|x| x.as_str()) {
                        if let Ok(bytes) = B64.decode(b) {
                            m.audio.push((bytes, rate));
                        }
                    }
                }
            }
        }
    }
    if let Some(ga) = get(&v, "goAway", "go_away") {
        m.go_away = Some(get(ga, "timeLeft", "time_left").map(|x| x.to_string()).unwrap_or_default());
    }
    if let Some(u) = get(&v, "sessionResumptionUpdate", "session_resumption_update") {
        if u.get("resumable").and_then(|x| x.as_bool()).unwrap_or(false) {
            if let Some(h) = get(u, "newHandle", "new_handle").and_then(|x| x.as_str()) {
                m.new_handle = Some(h.to_string());
            }
        }
    }
    m.usage = get(&v, "usageMetadata", "usage_metadata").cloned();
    if let Some(e) = v.get("error") {
        m.error = Some(e.to_string());
    }
    Ok(m)
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum ErrKind { Fatal, Config, Transient }

pub fn classify(msg: &str) -> ErrKind {
    let m = msg.to_lowercase();
    const FATAL: &[&str] = &["api key", "api_key", "permission", "unauthenticated", "unauthorized", "http 401", "http 403",
        "billing", "invalid_grant", "model not found", "is not found", "not found for api version", "1008"];
    const CONFIG: &[&str] = &["invalid argument", "invalid_argument", "unknown name", "cannot find field", "not supported",
        "unsupported", "1007", "invalid json payload", "http 400"];
    if FATAL.iter().any(|x| m.contains(x)) {
        ErrKind::Fatal
    } else if CONFIG.iter().any(|x| m.contains(x)) {
        ErrKind::Config
    } else {
        ErrKind::Transient
    }
}

// ================================================================== з'єднання
static CONN_SEQ: AtomicU64 = AtomicU64::new(0);

struct Conn {
    id: u64,
    started: Instant,
    tx: UnboundedSender<Message>,
    closed: Arc<AtomicBool>,
    closing: Arc<AtomicBool>,
    go_away: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    msgs: Arc<AtomicU64>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Conn {
    fn age(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
    fn is_dead(&self) -> bool {
        self.closed.load(Ordering::Relaxed) || self.closing.load(Ordering::Relaxed)
    }
    fn send_text(&self, s: String) -> bool {
        self.tx.send(Message::Text(s)).is_ok()
    }
    fn err(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }
}

pub struct Ctx {
    pub ev: UnboundedSender<EngineEvent>,
    pub stats: Stats,
    pub stop: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub handle: Arc<Mutex<Option<String>>>,
}

impl Ctx {
    fn status(&self, s: String, l: Level) {
        let _ = self.ev.send(EngineEvent::Status(s, l));
    }
    fn log(&self, s: String) {
        log::info!("{s}");
        let _ = self.ev.send(EngineEvent::Log(s));
    }
}

async fn open_conn(ep: &Endpoint, setup: String, ctx: &Ctx) -> Result<Conn, String> {
    let mut req = ep.url.as_str().into_client_request().map_err(|e| e.to_string())?;
    for (k, v) in &ep.headers {
        if let (Ok(name), Ok(val)) = (k.parse::<tokio_tungstenite::tungstenite::http::HeaderName>(), HeaderValue::from_str(v)) {
            req.headers_mut().insert(name, val);
        }
    }
    req.headers_mut().insert("user-agent", HeaderValue::from_static(concat!("strila/", env!("CARGO_PKG_VERSION"))));
    let t0 = Instant::now();
    let (ws, _resp) = match tokio::time::timeout(Duration::from_secs(25), tokio_tungstenite::connect_async(req)).await {
        Err(_) => return Err("тайм-аут підключення (25 с)".into()),
        Ok(Err(tokio_tungstenite::tungstenite::Error::Http(resp))) => {
            let body = resp.body().as_ref().map(|b| String::from_utf8_lossy(b).to_string()).unwrap_or_default();
            let msg = format!("HTTP {}: {}", resp.status().as_u16(), body.chars().take(1500).collect::<String>());
            log::error!("WebSocket відхилено: {msg}");
            return Err(msg);
        }
        Ok(Err(e)) => return Err(format!("WebSocket: {e}")),
        Ok(Ok(x)) => x,
    };
    let (mut sink, mut stream) = ws.split();
    log::info!("Setup: {}", setup);
    sink.send(Message::Text(setup)).await.map_err(|e| e.to_string())?;
    // чекаємо setupComplete
    let wait = async {
        while let Some(m) = stream.next().await {
            match m {
                Ok(Message::Text(s)) => {
                    if let Ok(p) = parse_server(s.as_bytes()) {
                        if p.setup_complete { return Ok(()); }
                        if let Some(e) = p.error { return Err(e); }
                    }
                }
                Ok(Message::Binary(b)) => {
                    if let Ok(p) = parse_server(&b) {
                        if p.setup_complete { return Ok(()); }
                        if let Some(e) = p.error { return Err(e); }
                    }
                }
                Ok(Message::Close(f)) => {
                    return Err(match f { Some(f) => format!("close {}: {}", u16::from(f.code), f.reason), None => "close".into() });
                }
                Ok(_) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("з'єднання закрито до setupComplete".to_string())
    };
    match tokio::time::timeout(Duration::from_secs(20), wait).await {
        Err(_) => return Err("тайм-аут setupComplete (20 с)".into()),
        Ok(Err(e)) => return Err(e),
        Ok(Ok(())) => {}
    }
    log::info!("З'єднання встановлено за {:.1} с", t0.elapsed().as_secs_f64());

    let id = CONN_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
    let closed = Arc::new(AtomicBool::new(false));
    let closing = Arc::new(AtomicBool::new(false));
    let go_away = Arc::new(AtomicBool::new(false));
    let error = Arc::new(Mutex::new(None));
    let msgs = Arc::new(AtomicU64::new(0));

    let (c1, e1) = (closed.clone(), error.clone());
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            let is_close = matches!(m, Message::Close(_));
            if let Err(e) = sink.send(m).await {
                e1.lock().unwrap().get_or_insert(format!("send: {e}"));
                c1.store(true, Ordering::Relaxed);
                break;
            }
            if is_close {
                break;
            }
        }
    });

    let (c2, cl2, g2, e2, m2) = (closed.clone(), closing.clone(), go_away.clone(), error.clone(), msgs.clone());
    let ev = ctx.ev.clone();
    let stats = ctx.stats.clone();
    let handle = ctx.handle.clone();
    let reader = tokio::spawn(async move {
        let handle_raw = |raw: &[u8]| {
            m2.fetch_add(1, Ordering::Relaxed);
            let p = match parse_server(raw) {
                Ok(p) => p,
                Err(e) => {
                    log::debug!("#{id}: не JSON ({e})");
                    return;
                }
            };
            if log::log_enabled!(log::Level::Debug) {
                log::debug!("#{id} ← src={:?} tgt={:?} audio={} goaway={:?} handle={}", p.src_text, p.tgt_text,
                            p.audio.len(), p.go_away, p.new_handle.is_some());
            }
            if let Some(tl) = &p.go_away {
                if !g2.swap(true, Ordering::Relaxed) {
                    log::info!("GoAway #{id}: залишилось {tl}");
                }
            }
            if let Some(h) = p.new_handle {
                *handle.lock().unwrap() = Some(h);
            }
            if let Some(l) = p.src_lang { let _ = ev.send(EngineEvent::Lang(l)); }
            if let Some(s) = p.src_text { let _ = ev.send(EngineEvent::Text(Ch::Src, s)); }
            if let Some(s) = p.tgt_text { let _ = ev.send(EngineEvent::Text(Ch::Tgt, s)); }
            for (a, rate) in p.audio {
                {
                    let mut st = stats.lock().unwrap();
                    st.recv_s += a.len() as f64 / 2.0 / rate as f64;
                    st.last_out_audio = Some(Instant::now());
                }
                let _ = ev.send(EngineEvent::Audio(a, rate));
            }
            if let Some(e) = p.error {
                log::warn!("#{id}: помилка від сервера: {e}");
                e2.lock().unwrap().get_or_insert(e);
            }
            if let Some(u) = p.usage { log::debug!("#{id} usage: {u}"); }
        };
        while let Some(m) = stream.next().await {
            match m {
                Ok(Message::Binary(b)) => handle_raw(&b),
                Ok(Message::Text(s)) => handle_raw(s.as_bytes()),
                Ok(Message::Close(f)) => {
                    if !cl2.load(Ordering::Relaxed) {
                        let why = match f { Some(f) => format!("close {}: {}", u16::from(f.code), f.reason), None => "close".into() };
                        log::warn!("#{id}: сервер закрив з'єднання ({why})");
                        e2.lock().unwrap().get_or_insert(why);
                    }
                    break;
                }
                Ok(_) => {}
                Err(e) => {
                    if !cl2.load(Ordering::Relaxed) {
                        log::warn!("#{id}: помилка читання: {e}");
                        e2.lock().unwrap().get_or_insert(e.to_string());
                    }
                    break;
                }
            }
        }
        c2.store(true, Ordering::Relaxed);
    });

    Ok(Conn { id, started: Instant::now(), tx, closed, closing, go_away, error, msgs, tasks: vec![writer, reader] })
}

fn close_conn(c: &Conn) {
    c.closing.store(true, Ordering::Relaxed);
    let _ = c.tx.send(Message::Close(None));
    let tasks: Vec<_> = c.tasks.iter().map(|t| t.abort_handle()).collect();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        for t in tasks {
            t.abort();
        }
    });
}

async fn drain_and_close(c: Conn, secs: f64, ctx_ev: UnboundedSender<EngineEvent>) {
    let _ = c.send_text(stream_end_message());
    let deadline = Instant::now() + Duration::from_secs_f64(secs.max(0.5));
    while Instant::now() < deadline && !c.closed.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    close_conn(&c);
    let msg = tf("st.closed", &[&c.id, &format!("{:.1}", c.age() / 60.0)]);
    log::info!("{msg} (повідомлень: {})", c.msgs.load(Ordering::Relaxed));
    let _ = ctx_ev.send(EngineEvent::Log(msg));
}

// ================================================================== рушій
pub type EndpointFn = Arc<dyn Fn() -> Result<Endpoint, EngineError> + Send + Sync>;

pub struct Engine {
    pub s: Settings,
    pub endpoint: EndpointFn,
    pub ctx: Ctx,
    use_compression: bool,
    use_resumption: bool,
    /// Інструкція й голос; вимикаються, якщо сервер відхиляє setup із ними.
    instruction: Option<String>,
    use_guidance: bool,
    active: Option<Conn>,
    buf: VecDeque<AudioChunk>,
    stream_ended: bool,
    gate_last_voice: Instant,
    preroll: VecDeque<AudioChunk>,
}

impl Engine {
    pub fn new(s: Settings, endpoint: EndpointFn, ctx: Ctx) -> Self {
        Self {
            use_compression: s.use_compression,
            use_resumption: s.session_strategy == "resume",
            instruction: s.system_instruction(),
            use_guidance: true,
            s, endpoint, ctx,
            active: None,
            buf: VecDeque::new(),
            stream_ended: false,
            gate_last_voice: Instant::now(),
            preroll: VecDeque::new(),
        }
    }

    pub fn cost_usd(stats: &StatsInner, s: &Settings) -> f64 {
        (stats.sent_s * s.audio_tokens_per_sec * s.price_in_per_m + stats.recv_s * s.audio_tokens_per_sec * s.price_out_per_m) / 1e6
    }

    async fn endpoint(&self) -> Result<Endpoint, EngineError> {
        let f = self.endpoint.clone();
        tokio::task::spawn_blocking(move || f()).await.map_err(|e| EngineError::Fatal(e.to_string()))?
    }

    async fn open(&mut self, with_handle: bool) -> Result<Conn, String> {
        let ep = self.endpoint().await.map_err(|e| format!("FATAL:{e}"))?;
        let handle = if with_handle && self.use_resumption { self.ctx.handle.lock().unwrap().clone() } else { None };
        // файл профілю перечитується при кожному з'єднанні (ротації ~раз на 10 хв)
        self.instruction = self.s.system_instruction();
        self.ctx.status(tf("st.connecting", &[&self.s.model]), Level::Info);
        log::info!("Підключення: {} ({}), model={}, handle={}, compression={}, resumption={}", ep.label, ep.url,
                   ep.model_path, handle.is_some(), self.use_compression, self.use_resumption);
        let setup = setup_message(&ep.model_path, &self.s.target_lang, self.s.echo_target, self.use_compression,
                                  self.s.compression_trigger_tokens, self.use_resumption, handle.as_deref(), self.guidance());
        open_conn(&ep, setup, &self.ctx).await
    }

    fn guidance(&self) -> Guidance<'_> {
        if !self.use_guidance {
            return Guidance::default();
        }
        Guidance { instruction: self.instruction.as_deref(), voice: self.s.voice() }
    }

    fn has_guidance(&self) -> bool {
        self.use_guidance && (self.instruction.is_some() || self.s.voice().is_some())
    }

    fn activate(&mut self, c: Conn) {
        {
            let mut st = self.ctx.stats.lock().unwrap();
            st.conn_started = Some(c.started);
            st.conn_label = format!("#{}", c.id);
        }
        let mut extras = vec![];
        if self.use_resumption { extras.push("resume"); }
        if self.use_compression { extras.push("compression"); }
        let info = if extras.is_empty() { self.s.model.clone() } else { format!("{}, {}", self.s.model, extras.join(", ")) };
        self.ctx.status(tf("st.connected", &[&c.id, &info]), Level::Ok);
        self.stream_ended = false;
        self.active = Some(c);
    }

    fn push_audio(&mut self, c: AudioChunk) {
        let max = ((self.s.max_input_buffer_s * 10.0) as usize).max(10);
        if c.level_db > self.s.silence_db {
            self.ctx.stats.lock().unwrap().last_voice = Some(c.t);
        }
        self.buf.push_back(c);
        while self.buf.len() > max {
            self.buf.pop_front();
            self.ctx.stats.lock().unwrap().dropped_s += 0.1;
        }
    }

    fn flush_audio(&mut self) {
        let Some(conn) = self.active.as_ref() else { return };
        if conn.is_dead() {
            return;
        }
        let gate = self.s.gate_enabled;
        let hang = Duration::from_millis(self.s.gate_hang_ms);
        let mut sent = 0.0;
        while let Some(c) = self.buf.pop_front() {
            if gate {
                if c.level_db > self.s.gate_threshold_db {
                    self.gate_last_voice = c.t;
                }
                if c.t.saturating_duration_since(self.gate_last_voice) > hang {
                    self.preroll.push_back(c);
                    while self.preroll.len() > 4 { self.preroll.pop_front(); }
                    if !self.stream_ended {
                        conn.send_text(stream_end_message());
                        self.stream_ended = true;
                    }
                    continue;
                }
                if self.stream_ended {
                    while let Some(p) = self.preroll.pop_front() {
                        conn.send_text(audio_message(&p.pcm));
                        sent += 0.1;
                    }
                }
            }
            if !conn.send_text(audio_message(&c.pcm)) {
                self.buf.push_front(c);
                break;
            }
            self.stream_ended = false;
            sent += 0.1;
        }
        let mut st = self.ctx.stats.lock().unwrap();
        st.sent_s += sent;
        st.buffer_s = self.buf.len() as f32 * 0.1;
    }

    /// Обробка помилки підключення. Ok(true) = зупинитися.
    async fn on_connect_error(&mut self, e: String, fails: u32, backoff: f64) -> Result<bool, EngineError> {
        if let Some(f) = e.strip_prefix("FATAL:") {
            return Err(EngineError::Fatal(f.to_string()));
        }
        let kind = classify(&e);
        log::warn!("Невдале підключення ({kind:?}, спроба {}): {e}", fails + 1);
        if e.contains("HTTP 404") {
            self.ctx.status(t("st.http404").into(), Level::Error);
            if fails >= 2 {
                return Err(EngineError::Fatal(e));
            }
        }
        match kind {
            ErrKind::Fatal => return Err(EngineError::Fatal(e)),
            ErrKind::Config => {
                if self.use_compression {
                    self.use_compression = false;
                    self.ctx.status(t("st.no_compression").into(), Level::Warn);
                    return Ok(false);
                }
                if self.use_resumption {
                    self.use_resumption = false;
                    *self.ctx.handle.lock().unwrap() = None;
                    self.ctx.status(t("st.no_resume").into(), Level::Warn);
                    return Ok(false);
                }
                if self.has_guidance() {
                    self.use_guidance = false;
                    self.ctx.status(t("st.no_instructions").into(), Level::Warn);
                    return Ok(false);
                }
                if fails >= 3 {
                    return Err(EngineError::Fatal(e));
                }
            }
            ErrKind::Transient => {}
        }
        *self.ctx.handle.lock().unwrap() = None;
        let short: String = e.chars().take(160).collect();
        self.ctx.status(tf("st.retry", &[&short, &format!("{backoff:.0}")]), Level::Warn);
        Ok(self.sleep(backoff).await)
    }

    async fn sleep(&self, secs: f64) -> bool {
        let end = Instant::now() + Duration::from_secs_f64(secs);
        while Instant::now() < end {
            if self.ctx.stop.load(Ordering::Relaxed) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.ctx.stop.load(Ordering::Relaxed)
    }

    pub async fn run(mut self, mut audio_rx: UnboundedReceiver<AudioChunk>) -> Result<(), EngineError> {
        let mut backoff = 1.0f64;
        let mut fails = 0u32;
        let mut last_check = Instant::now();
        let res = loop {
            if self.ctx.stop.load(Ordering::Relaxed) {
                break Ok(());
            }
            while let Ok(c) = audio_rx.try_recv() {
                self.push_audio(c);
            }
            if self.active.is_none() {
                match self.open(true).await {
                    Ok(c) => {
                        self.activate(c);
                        backoff = 1.0;
                        fails = 0;
                    }
                    Err(e) => {
                        match self.on_connect_error(e, fails, backoff).await {
                            Err(f) => break Err(f),
                            Ok(true) => break Ok(()),
                            Ok(false) => {}
                        }
                        fails += 1;
                        backoff = (backoff * 2.0).min(30.0);
                    }
                }
                continue;
            }
            // пауза: один раз повідомляємо кінець потоку
            if self.ctx.paused.load(Ordering::Relaxed) && !self.stream_ended && self.buf.is_empty() {
                if let Some(c) = &self.active { c.send_text(stream_end_message()); }
                self.stream_ended = true;
            }
            self.flush_audio();

            if last_check.elapsed() >= Duration::from_millis(250) {
                last_check = Instant::now();
                if let Some(reason) = self.rotation_reason() {
                    let lived = self.active.as_ref().map(|c| c.age()).unwrap_or(0.0);
                    if let Err(e) = self.rotate(reason, backoff).await {
                        break Err(e);
                    }
                    backoff = if reason == "lost" && lived < 5.0 { (backoff * 2.0).min(30.0) } else { 1.0 };
                    continue;
                }
            }
            tokio::select! {
                c = audio_rx.recv() => {
                    match c { Some(c) => self.push_audio(c), None => { if self.sleep(0.05).await { break Ok(()) } } }
                }
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
        };
        if let Some(c) = self.active.take() {
            close_conn(&c);
        }
        res
    }

    fn rotation_reason(&self) -> Option<&'static str> {
        let c = self.active.as_ref()?;
        let st = self.ctx.stats.lock().unwrap();
        let now = Instant::now();
        let silent = st.last_voice.map(|t| now.saturating_duration_since(t).as_secs_f64()).unwrap_or(99.0);
        let out_idle = st.last_out_audio.map(|t| now.saturating_duration_since(t).as_secs_f64()).unwrap_or(99.0);
        let age = c.age();
        if c.closed.load(Ordering::Relaxed) {
            Some("lost")
        } else if c.go_away.load(Ordering::Relaxed) {
            Some("goaway")
        } else if age > self.s.rotate_hard_min * 60.0 {
            Some("hard")
        } else if age > self.s.rotate_soft_min * 60.0 && silent > 0.6 && out_idle > 0.6 {
            Some("soft")
        } else {
            None
        }
    }

    async fn rotate(&mut self, reason: &'static str, backoff: f64) -> Result<(), EngineError> {
        let old = self.active.take().unwrap();
        let why = t(match reason { "lost" => "rot.lost", "goaway" => "rot.goaway", "hard" => "rot.hard", _ => "rot.soft" });
        self.ctx.log(tf("st.rotation", &[&old.id, &why]));
        if reason == "lost" {
            if let Some(err) = old.err() {
                self.ctx.log(format!("→ {err}"));
                match classify(&err) {
                    ErrKind::Fatal => {
                        close_conn(&old);
                        return Err(EngineError::Fatal(err));
                    }
                    ErrKind::Config if old.age() < 10.0 => {
                        if self.use_compression {
                            self.use_compression = false;
                            self.ctx.status(t("st.no_compression").into(), Level::Warn);
                        } else if self.use_resumption {
                            self.use_resumption = false;
                            *self.ctx.handle.lock().unwrap() = None;
                            self.ctx.status(t("st.no_resume").into(), Level::Warn);
                        } else if self.has_guidance() {
                            self.use_guidance = false;
                            self.ctx.status(t("st.no_instructions").into(), Level::Warn);
                        }
                    }
                    _ => {}
                }
            }
            close_conn(&old);
            let buf_s = self.buf.len() as f32 * 0.1;
            self.ctx.stats.lock().unwrap().reconnects += 1;
            self.ctx.status(tf("st.lost", &[&format!("{buf_s:.1}")]), Level::Warn);
            if old.age() < 5.0 {
                self.sleep(backoff).await;
            }
            return Ok(());
        }
        if self.use_resumption {
            drain_and_close(old, self.s.overlap_drain_s.min(1.5), self.ctx.ev.clone()).await;
            let new = match self.open(true).await {
                Ok(c) => Ok(c),
                Err(e) if e.starts_with("FATAL:") => return Err(EngineError::Fatal(e[6..].to_string())),
                Err(e) => {
                    self.ctx.log(format!("resume: {e}"));
                    *self.ctx.handle.lock().unwrap() = None;
                    self.open(false).await
                }
            };
            match new {
                Ok(c) => self.activate(c),
                Err(e) => self.ctx.status(tf("st.retry", &[&e, &"1"]), Level::Warn),
            }
        } else {
            match self.open(false).await {
                Ok(c) => {
                    self.activate(c);
                    tokio::spawn(drain_and_close(old, self.s.overlap_drain_s, self.ctx.ev.clone()));
                }
                Err(e) => {
                    if let Some(f) = e.strip_prefix("FATAL:") {
                        close_conn(&old);
                        return Err(EngineError::Fatal(f.to_string()));
                    }
                    self.ctx.status(tf("st.retry", &[&e, &"2"]), Level::Warn);
                    let mut old = old;
                    if reason == "soft" {
                        old.started = Instant::now() - Duration::from_secs_f64(self.s.rotate_soft_min * 60.0 - 30.0);
                    }
                    self.active = Some(old);
                    self.sleep(2.0).await;
                    return Ok(());
                }
            }
        }
        self.ctx.stats.lock().unwrap().reconnects += 1;
        Ok(())
    }
}

/// Одноразова перевірка з'єднання (для кнопки «Перевірити з'єднання»).
pub async fn test_connection(s: Settings, endpoint: EndpointFn) -> Result<String, String> {
    let ep = tokio::task::spawn_blocking(move || endpoint()).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = Ctx { ev: tx, stats: Arc::new(Mutex::new(StatsInner::default())), stop: Arc::new(AtomicBool::new(false)),
                    paused: Arc::new(AtomicBool::new(false)), handle: Arc::new(Mutex::new(None)) };
    let instruction = s.system_instruction();
    let setup = setup_message(&ep.model_path, &s.target_lang, false, false, 0, false, None,
                              Guidance { instruction: instruction.as_deref(), voice: s.voice() });
    let c = open_conn(&ep, setup, &ctx).await?;
    c.send_text(audio_message(&vec![0u8; 3200]));
    tokio::time::sleep(Duration::from_millis(300)).await;
    close_conn(&c);
    Ok(format!("{} · {}", s.model, ep.label))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setup_matches_sdk_shape() {
        let s = setup_message("models/m", "uk", false, true, 0, true, None, Guidance::default());
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["setup"]["generationConfig"]["translationConfig"]["targetLanguageCode"], "uk");
        assert_eq!(v["setup"]["generationConfig"]["responseModalities"][0], "AUDIO");
        assert!(v["setup"]["contextWindowCompression"]["slidingWindow"].is_object());
        assert!(v["setup"]["sessionResumption"].is_object());
        assert!(v["setup"].get("inputAudioTranscription").is_some());
        let a: Value = serde_json::from_str(&audio_message(&[1, 2])).unwrap();
        assert_eq!(a["realtimeInput"]["audio"]["data"], "AQI=");
    }
    #[test]
    fn parse_messages() {
        let raw = r#"{"serverContent":{"inputTranscription":{"text":" Hello"},"outputTranscription":{"text":" Привіт"},
            "modelTurn":{"parts":[{"inlineData":{"mimeType":"audio/pcm;rate=24000","data":"AQI="}}]}}}"#;
        let m = parse_server(raw.as_bytes()).unwrap();
        assert_eq!(m.src_text.as_deref(), Some(" Hello"));
        assert_eq!(m.tgt_text.as_deref(), Some(" Привіт"));
        assert_eq!(m.audio[0], (vec![1, 2], 24000));
        assert_eq!(m.src_lang, None);
        let l = parse_server(r#"{"serverContent":{"inputTranscription":{"text":"Добрий день","languageCode":"uk-UA"}}}"#.as_bytes()).unwrap();
        assert_eq!(l.src_lang.as_deref(), Some("uk"));
        assert_eq!(guess_lang("середній бал 91", "en", "uk").as_deref(), Some("uk"));
        assert_eq!(guess_lang("average score", "en", "uk").as_deref(), Some("en"));
        assert_eq!(guess_lang("score", "en", "pl"), None);
        assert_eq!(guess_lang("раз новой украинской власти", "uk", "en").as_deref(), Some("ru"));
        assert_eq!(guess_lang("залутали грађани", "uk", "en").as_deref(), Some("sr"));
        assert_eq!(guess_lang("Він розлігся і науки", "uk", "en").as_deref(), Some("uk"));
        let g = parse_server(br#"{"goAway":{"timeLeft":"5s"}}"#).unwrap();
        assert!(g.go_away.is_some());
        let h = parse_server(br#"{"sessionResumptionUpdate":{"newHandle":"abc","resumable":true}}"#).unwrap();
        assert_eq!(h.new_handle.as_deref(), Some("abc"));
        assert!(parse_server(br#"{"setupComplete":{}}"#).unwrap().setup_complete);
    }
    #[test]
    fn classify_errors() {
        assert_eq!(classify("close 1008: API key not valid"), ErrKind::Fatal);
        assert_eq!(classify("close 1007: Invalid argument context_window_compression"), ErrKind::Config);
        assert_eq!(classify("WebSocket: connection reset"), ErrKind::Transient);
    }
    #[test]
    fn endpoints() {
        let sec = Secrets::new();
        sec.set(GEMINI_KEY, "AIzaTESTKEY000000000000000000000");
        sec.set(VERTEX_KEY, "vx-test-key-123456");
        let mut s = Settings::default();
        let e = build_endpoint(&s, &sec).unwrap();
        assert!(e.url.contains("generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"));
        assert_eq!(e.model_path, "models/gemini-4-live-translate");
        s.backend = BACKEND_VERTEX_EXPRESS.into();
        let e = build_endpoint(&s, &sec).unwrap();
        assert!(e.url.starts_with("wss://aiplatform.googleapis.com/ws/google.cloud.aiplatform.v1beta1.LlmBidiService"));
        assert_eq!(e.model_path, "publishers/google/models/gemini-4-live-translate");
        sec.set(GEMINI_KEY, "");
        sec.set(VERTEX_KEY, "");
    }
}

#[cfg(test)]
pub(crate) mod engine_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::net::TcpListener;

    #[derive(Default)]
    pub(crate) struct Behaviour {
        reject_compression: bool,
        reject_instruction: bool,
        goaway_after: Option<f64>,
        kill_after: Option<f64>,
        resumable: bool,
        killed: AtomicBool,
        connects: Mutex<Vec<Value>>,
        audio_msgs: AtomicUsize,
    }

    pub(crate) async fn fake_server(beh: Arc<Behaviour>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let mut conn_no = 0u32;
            while let Ok((tcp, _)) = listener.accept().await {
                conn_no += 1;
                let beh = beh.clone();
                let n = conn_no;
                tokio::spawn(async move {
                    let ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
                    let (mut tx, mut rx) = ws.split();
                    let setup: Value = match rx.next().await {
                        Some(Ok(Message::Text(s))) => serde_json::from_str(&s).unwrap(),
                        _ => return,
                    };
                    beh.connects.lock().unwrap().push(setup.clone());
                    if beh.reject_compression && setup["setup"].get("contextWindowCompression").is_some() {
                        let _ = tx.send(Message::Close(Some(tokio_tungstenite::tungstenite::protocol::CloseFrame {
                            code: 1007u16.into(), reason: "Invalid argument: context_window_compression".into() }))).await;
                        return;
                    }
                    if beh.reject_instruction && setup["setup"].get("systemInstruction").is_some() {
                        let _ = tx.send(Message::Close(Some(tokio_tungstenite::tungstenite::protocol::CloseFrame {
                            code: 1007u16.into(), reason: "Invalid argument: system_instruction".into() }))).await;
                        return;
                    }
                    tx.send(Message::Binary(br#"{"setupComplete":{}}"#.to_vec())).await.unwrap();
                    let got = Arc::new(AtomicUsize::new(0));
                    let g2 = got.clone();
                    let b2 = beh.clone();
                    let reader = tokio::spawn(async move {
                        while let Some(Ok(m)) = rx.next().await {
                            if let Message::Text(s) = m {
                                if s.contains("\"audio\"") {
                                    g2.fetch_add(1, Ordering::Relaxed);
                                    b2.audio_msgs.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                        }
                    });
                    let t0 = Instant::now();
                    let mut k = 0;
                    let mut ga = false;
                    loop {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        k += 1;
                        if got.load(Ordering::Relaxed) > 0 {
                            let msg = json!({"serverContent": {
                                "inputTranscription": {"text": format!(" word{n}.{k}.")},
                                "outputTranscription": {"text": format!(" слово{n}.{k}.")},
                                "modelTurn": {"parts": [{"inlineData": {"mimeType": "audio/pcm;rate=24000", "data": B64.encode(vec![1u8; 4800])}}]}
                            }});
                            if tx.send(Message::Binary(msg.to_string().into_bytes())).await.is_err() { break; }
                        }
                        if beh.resumable {
                            let _ = tx.send(Message::Text(json!({"sessionResumptionUpdate": {"newHandle": format!("h{n}-{k}"), "resumable": true}}).to_string())).await;
                        }
                        let age = t0.elapsed().as_secs_f64();
                        if let Some(g) = beh.goaway_after {
                            if age > g && !ga {
                                ga = true;
                                let _ = tx.send(Message::Text(r#"{"goAway":{"timeLeft":"5s"}}"#.into())).await;
                            }
                        }
                        if let Some(kk) = beh.kill_after {
                            if age > kk && !beh.killed.swap(true, Ordering::Relaxed) {
                                reader.abort();
                                return; // обрив TCP без close-кадру
                            }
                        }
                    }
                });
            }
        });
        format!("ws://{addr}/ws")
    }

    async fn run_engine(s: Settings, beh: Arc<Behaviour>, secs: f64) -> (Arc<Mutex<StatsInner>>, Vec<EngineEvent>, Result<(), EngineError>) {
        let url = fake_server(beh).await;
        let ep: EndpointFn = Arc::new(move || Ok(Endpoint { url: url.clone(), model_path: "models/test".into(), headers: vec![], label: "fake".into() }));
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
        let stats = Arc::new(Mutex::new(StatsInner::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let ctx = Ctx { ev: ev_tx, stats: stats.clone(), stop: stop.clone(), paused: Arc::new(AtomicBool::new(false)),
                        handle: Arc::new(Mutex::new(None)) };
        let (atx, arx) = tokio::sync::mpsc::unbounded_channel();
        let eng = tokio::spawn(Engine::new(s, ep, ctx).run(arx));
        let st2 = stop.clone();
        let feeder = tokio::spawn(async move {
            let mut i = 0u64;
            while !st2.load(Ordering::Relaxed) {
                let lvl = if (i / 10) % 2 == 0 { -20.0 } else { -70.0 };
                let _ = atx.send(AudioChunk { pcm: vec![0u8; 3200], level_db: lvl, t: Instant::now() });
                i += 1;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        tokio::time::sleep(Duration::from_secs_f64(secs)).await;
        stop.store(true, Ordering::Relaxed);
        let res = tokio::time::timeout(Duration::from_secs(10), eng).await.unwrap().unwrap();
        feeder.abort();
        let mut evs = vec![];
        while let Ok(e) = ev_rx.try_recv() { evs.push(e); }
        (stats, evs, res)
    }

    fn statuses(evs: &[EngineEvent]) -> String {
        evs.iter().filter_map(|e| match e { EngineEvent::Status(s, _) | EngineEvent::Log(s) => Some(s.clone()), _ => None }).collect::<Vec<_>>().join(" | ")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn overlap_rotation() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let mut s = Settings::default();
        s.rotate_soft_min = 1.5 / 60.0;
        s.rotate_hard_min = 3.0 / 60.0;
        s.overlap_drain_s = 0.5;
        let beh = Arc::new(Behaviour::default());
        let (stats, evs, res) = run_engine(s, beh.clone(), 7.0).await;
        assert!(res.is_ok());
        let n = beh.connects.lock().unwrap().len();
        assert!(n >= 3, "connects {n}: {}", statuses(&evs));
        let st = stats.lock().unwrap();
        assert!(st.reconnects >= 2 && st.recv_s > 0.5 && st.sent_s > 4.0, "{} {} {}", st.reconnects, st.recv_s, st.sent_s);
        assert!(evs.iter().filter(|e| matches!(e, EngineEvent::Text(Ch::Tgt, _))).count() > 5);
        let first = &beh.connects.lock().unwrap()[0];
        assert_eq!(first["setup"]["generationConfig"]["translationConfig"]["targetLanguageCode"], "uk");
        assert!(first["setup"].get("sessionResumption").is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn goaway_resume_uses_handle() {
        let mut s = Settings::default();
        s.session_strategy = "resume".into();
        s.rotate_soft_min = 100.0;
        s.rotate_hard_min = 100.0;
        s.overlap_drain_s = 0.3;
        let beh = Arc::new(Behaviour { goaway_after: Some(1.5), resumable: true, ..Default::default() });
        let (_st, evs, res) = run_engine(s, beh.clone(), 5.0).await;
        assert!(res.is_ok());
        let c = beh.connects.lock().unwrap();
        assert!(c.len() >= 2, "{}", statuses(&evs));
        let h = c[1]["setup"]["sessionResumption"]["handle"].as_str().unwrap_or("");
        assert!(h.starts_with("h1-"), "handle {h}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn compression_fallback_and_lost_connection() {
        let mut s = Settings::default();
        s.rotate_soft_min = 100.0;
        s.rotate_hard_min = 100.0;
        let beh = Arc::new(Behaviour { reject_compression: true, kill_after: Some(1.0), ..Default::default() });
        let (_st, evs, res) = run_engine(s, beh.clone(), 6.0).await;
        assert!(res.is_ok(), "{:?}", res.err());
        let c = beh.connects.lock().unwrap();
        assert!(c[0]["setup"].get("contextWindowCompression").is_some());
        assert!(c[1]["setup"].get("contextWindowCompression").is_none());
        assert!(c.len() >= 3, "{} {}", c.len(), statuses(&evs));
        assert!(beh.audio_msgs.load(Ordering::Relaxed) > 20);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn instruction_sent_then_dropped_if_rejected() {
        let mut s = Settings::default();
        s.rotate_soft_min = 100.0;
        s.rotate_hard_min = 100.0;
        s.use_compression = false;
        s.instructions_text = "Formal register.".into();
        s.glossary_text = "work package = робочий пакет".into();
        let beh = Arc::new(Behaviour { reject_instruction: true, ..Default::default() });
        let (_st, evs, res) = run_engine(s, beh.clone(), 4.0).await;
        assert!(res.is_ok(), "{:?}", res.err());
        let c = beh.connects.lock().unwrap();
        let first = c[0]["setup"]["systemInstruction"]["parts"][0]["text"].as_str().unwrap_or("");
        assert!(first.contains("Formal register.") && first.contains("\"work package\" → \"робочий пакет\""), "{first}");
        assert!(c.iter().skip(1).all(|x| x["setup"].get("systemInstruction").is_none()), "{}", statuses(&evs));
        assert!(beh.audio_msgs.load(Ordering::Relaxed) > 10);
    }

    #[test]
    fn setup_carries_guidance() {
        let v: Value = serde_json::from_str(&setup_message("models/gemini-4-live-translate", "uk", false, false, 0, false, None,
            Guidance { instruction: Some("Use formal address."), voice: Some("Kore") })).unwrap();
        assert_eq!(v["setup"]["systemInstruction"]["parts"][0]["text"], "Use formal address.");
        assert_eq!(v["setup"]["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"], "Kore");
        let bare: Value = serde_json::from_str(&setup_message("m", "uk", false, false, 0, false, None, Guidance::default())).unwrap();
        assert!(bare["setup"].get("systemInstruction").is_none());
        assert!(bare["setup"]["generationConfig"].get("speechConfig").is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn http_404_is_reported() {
        let ep: EndpointFn = Arc::new(|| Ok(Endpoint { url: "ws://127.0.0.1:9/nothing".into(), model_path: "m".into(), headers: vec![], label: "x".into() }));
        let r = test_connection(Settings::default(), ep).await;
        assert!(r.is_err());
    }
}
