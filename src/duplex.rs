//! Gemini Live Duplex: повнодуплексна голосова розмова (модель слухає й говорить одночасно,
//! підтакує й перебиває) через Live Interactions API.
//!
//! Протокол: взаємодія створюється REST-запитом `POST /v1beta/interactions` (store: false), далі
//! WebSocket `…/v1beta/interactions/live` приєднується до неї повідомленням `interaction.connect`.
//! Звук іде безперервно 100-мс шматками PCM 16 кГц; у паузах і коли мікрофон вимкнено йде тиша,
//! бо інакше сесія завершиться через 60 с простою. Відповідь: PCM 24 кГц і транскрипти.
//! На `interaction.requires_reconnection` клієнт під'єднується до тієї самої взаємодії ще раз.
//! Ручного VAD і налаштувань чутливості модель не має; підтакування й перебивання задаються
//! рядками «Backchannel: LOW/HIGH» і «Interruption: LOW/HIGH» в інструкції.

use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

pub const DEFAULT_MODEL: &str = "gemini-live-duplex-1";
pub const DEFAULT_VOICE: &str = "Fola";
pub const REST_BASE: &str = "https://generativelanguage.googleapis.com";
pub const WS_URL: &str = "wss://generativelanguage.googleapis.com/v1beta/interactions/live";
/// 100 мс тиші PCM16 16 кГц
const SILENCE: [u8; 3200] = [0u8; 3200];

#[derive(Clone, Debug, Default)]
pub struct Opts {
    pub model: String,
    pub voice: String,
    /// BCP-47, наприклад en-US, uk-UA
    pub language: String,
    /// low, medium, high
    pub thinking: String,
    /// low або high
    pub backchannel: String,
    /// low або high
    pub interruption: String,
    pub search: bool,
    /// assistant, interpreter, custom
    pub role: String,
    pub instruction: String,
    /// інструкції й глосарій профілю перекладу
    pub context: String,
    pub source_lang: String,
    pub target_lang: String,
}

/// Повна системна інструкція з роллю, контекстом і м'якими перемикачами Duplex.
pub fn system_instruction(o: &Opts) -> String {
    let ln = |c: &str| crate::dub::lang_name(c).split(" (").next().unwrap_or("").to_string();
    let mut s = match o.role.as_str() {
        "interpreter" => format!(
            "You are a professional simultaneous interpreter between {a} and {b}. Whenever someone speaks {a}, say the same in {b}; \
whenever someone speaks {b}, say the same in {a}. Speak in the first person as the speaker, keep the meaning, names and numbers, \
and add nothing of your own: no greetings, comments, answers or questions. If nothing is said, stay silent.",
            a = ln(&o.source_lang), b = ln(&o.target_lang)),
        "custom" => o.instruction.trim().to_string(),
        _ => "You are a helpful, concise voice assistant for the user during work. Answer in the language the user speaks, \
keep replies short and to the point, and say when you are not sure.".to_string(),
    };
    if o.role != "custom" && !o.instruction.trim().is_empty() {
        s.push_str(&format!("\n\nAdditional instructions:\n{}", o.instruction.trim()));
    }
    if !o.context.trim().is_empty() {
        s.push_str(&format!("\n\nTerminology and context (follow it):\n{}", o.context.trim()));
    }
    let lvl = |v: &str| if v.eq_ignore_ascii_case("high") { "HIGH" } else { "LOW" };
    s.push_str(&format!("\n\nBackchannel: {}\nInterruption: {}", lvl(&o.backchannel), lvl(&o.interruption)));
    s
}

/// Тіло запиту створення взаємодії.
pub fn create_body(o: &Opts) -> Value {
    let model = if o.model.trim().is_empty() { DEFAULT_MODEL } else { o.model.trim() };
    let voice = if o.voice.trim().is_empty() { DEFAULT_VOICE } else { o.voice.trim() };
    let mut speech = json!({"voice": voice});
    if !o.language.trim().is_empty() {
        speech["language"] = json!(o.language.trim());
    }
    let thinking = match o.thinking.as_str() { "low" | "high" => o.thinking.as_str(), _ => "medium" };
    let mut body = json!({
        "model": model,
        "store": false,
        "system_instruction": system_instruction(o),
        "generation_config": {
            "thinking_level": thinking,
            "speech_config": [speech],
            "audio_config": {"input_stream": "audio/pcm;rate=16000"}
        }
    });
    if o.search {
        body["tools"] = json!([{"type": "google_search"}]);
    }
    body
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Status(String),
    /// source: user або model
    Transcript { id: String, source: String, text: String, done: bool },
    /// модель закінчила репліку (status idle)
    Idle,
    Error(String),
    Ended,
}

/// Розбір повідомлення сервера. Повертає подію й, для аудіо, PCM 24 кГц.
pub fn parse(raw: &str, sources: &mut std::collections::HashMap<String, String>) -> (Option<Event>, Option<Vec<u8>>, bool) {
    let Ok(v) = serde_json::from_str::<Value>(raw) else { return (None, None, false) };
    let ty = v["event_type"].as_str().or(v["type"].as_str()).unwrap_or("");
    let id = v["transcript_id"].as_str().unwrap_or("").to_string();
    match ty {
        "output.audio.append" => {
            let pcm = base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().unwrap_or("")).ok();
            (None, pcm, false)
        }
        "output.transcript.start" => {
            sources.insert(id, v["source"].as_str().unwrap_or("model").to_string());
            (None, None, false)
        }
        "output.transcript.delta" => {
            if v["transcription_type"].as_str() == Some("interim") {
                return (None, None, false);
            }
            let source = v["source"].as_str().map(String::from).or_else(|| sources.get(&id).cloned()).unwrap_or_else(|| "model".into());
            let text = v["text"].as_str().or(v["delta"].as_str()).unwrap_or("").to_string();
            (Some(Event::Transcript { id, source, text, done: false }), None, false)
        }
        "output.transcript.stop" => {
            let source = sources.remove(&id).unwrap_or_else(|| "model".into());
            (Some(Event::Transcript { id, source, text: String::new(), done: true }), None, false)
        }
        "interaction.status_update" => match v["status"].as_str().unwrap_or("") {
            "idle" => (Some(Event::Idle), None, false),
            "failed" | "cancelled" | "completed" => (Some(Event::Ended), None, false),
            s => (Some(Event::Status(s.to_string())), None, false),
        },
        "interaction.completed" => (Some(Event::Ended), None, false),
        "interaction.requires_reconnection" => (None, None, true),
        "error" => {
            let m = v["error"]["message"].as_str().or(v["message"].as_str()).unwrap_or("error").to_string();
            (Some(Event::Error(m)), None, false)
        }
        _ => (None, None, false),
    }
}

/// Рядок `id` взаємодії з відповіді REST (`id`, або `name` у вигляді interactions/…).
pub fn interaction_id(v: &Value) -> Option<String> {
    v["id"].as_str().or(v["interaction"]["id"].as_str()).or(v["name"].as_str())
        .map(|s| s.rsplit('/').next().unwrap_or(s).to_string()).filter(|s| !s.is_empty())
}

pub type OnEvent = Arc<dyn Fn(Event) + Send + Sync>;

/// Запущена розмова. Знищення або `stop` завершує її.
pub struct Session {
    stop: Arc<AtomicBool>,
    pub muted: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    /// Запускає розмову: захоплення мікрофона, відтворення, з'єднання. `rest_base`/`ws_url` для тестів.
    #[allow(clippy::too_many_arguments)]
    pub fn start(o: Opts, key: String, input: String, output: String, volume: f32, rest_base: String, ws_url: String,
                 on_event: OnEvent) -> Result<Self, String> {
        if key.trim().is_empty() {
            return Err(crate::i18n::t("trn.no_key").into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let muted = Arc::new(AtomicBool::new(false));
        let (st, mu) = (stop.clone(), muted.clone());
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let worker = std::thread::Builder::new().name("duplex".into()).spawn(move || {
            // потоки cpal не можна передавати між потоками, тож пристрої відкриваються тут
            let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(64);
            let sink: crate::audio::ChunkSink = Arc::new(move |c: crate::audio::AudioChunk| { let _ = tx.try_send(c.pcm); });
            let (_in_stream, player) = match (|| -> Result<_, String> {
                let (i, _) = crate::audio::start_input(&input, false, "mix", 0.0, sink, None)?;
                let (out_stream, p) = crate::audio::start_player(&output, volume, 30.0, "duplex")?;
                Ok(((i, out_stream), p))
            })() {
                Ok(v) => { let _ = ready_tx.send(Ok(())); v }
                Err(e) => { let _ = ready_tx.send(Err(e)); return; }
            };
            let play: Arc<dyn Fn(&[u8]) + Send + Sync> = Arc::new(move |pcm: &[u8]| { let _ = player.feed_pcm16(pcm, 24_000); });
            run_blocking(o, key, rest_base, ws_url, rx, mu, st, play, on_event);
        }).map_err(|e| e.to_string())?;
        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Self { stop, muted, worker: Some(worker) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("audio devices did not start".into()),
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Створення взаємодії й цикл з'єднань (з перепідключенням) до зупинки.
#[allow(clippy::too_many_arguments)]
pub fn run_blocking(o: Opts, key: String, rest_base: String, ws_url: String, audio: mpsc::Receiver<Vec<u8>>, muted: Arc<AtomicBool>,
                    stop: Arc<AtomicBool>, play: Arc<dyn Fn(&[u8]) + Send + Sync>, on_event: OnEvent) {
    on_event(Event::Status("creating".into()));
    let agent = if rest_base.starts_with("http://127.0.0.1") {
        crate::net::agent_builder().try_proxy_from_env(false).timeout_read(Duration::from_secs(30)).build()
    } else {
        crate::net::agent()
    };
    let created = agent.post(&format!("{}/v1beta/interactions", rest_base.trim_end_matches('/')))
        .set("x-goog-api-key", key.trim()).send_json(create_body(&o));
    let id = match created {
        Ok(r) => match r.into_json::<Value>().ok().as_ref().and_then(interaction_id) {
            Some(id) => id,
            None => { on_event(Event::Error("no interaction id".into())); on_event(Event::Ended); return; }
        },
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["error"]["message"].as_str().map(String::from)).unwrap_or(body);
            on_event(Event::Error(format!("HTTP {code}: {msg}")));
            on_event(Event::Ended);
            return;
        }
        Err(e) => { on_event(Event::Error(e.to_string())); on_event(Event::Ended); return; }
    };
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => { on_event(Event::Error(e.to_string())); return; }
    };
    let audio = Arc::new(std::sync::Mutex::new(audio));
    rt.block_on(async {
        let mut attempts = 0;
        while !stop.load(Ordering::Relaxed) {
            on_event(Event::Status(if attempts == 0 { "connecting".into() } else { "reconnecting".into() }));
            match connect_once(&id, &key, &ws_url, audio.clone(), &muted, &stop, &play, &on_event).await {
                Ok(true) => { attempts = 0; continue; } // сервер попросив перепідключитися
                Ok(false) => break,
                Err(e) => {
                    attempts += 1;
                    if attempts > 3 {
                        on_event(Event::Error(e));
                        break;
                    }
                    log::warn!("duplex: {e}; reconnecting");
                    tokio::time::sleep(Duration::from_secs(attempts)).await;
                }
            }
        }
    });
    on_event(Event::Ended);
}

/// Одне з'єднання. Ok(true): треба перепідключитися; Ok(false): розмову завершено.
#[allow(clippy::too_many_arguments)]
async fn connect_once(id: &str, key: &str, ws_url: &str, audio: Arc<std::sync::Mutex<mpsc::Receiver<Vec<u8>>>>, muted: &AtomicBool,
                      stop: &AtomicBool, play: &Arc<dyn Fn(&[u8]) + Send + Sync>, on_event: &OnEvent) -> Result<bool, String> {
    let mut req = ws_url.into_client_request().map_err(|e| e.to_string())?;
    req.headers_mut().insert("x-goog-api-key", key.trim().parse().map_err(|_| "bad key")?);
    let (ws, _) = tokio::time::timeout(Duration::from_secs(25), tokio_tungstenite::connect_async(req)).await
        .map_err(|_| "connect timeout".to_string())?.map_err(|e| e.to_string())?;
    let (mut tx, mut rx) = ws.split();
    tx.send(Message::Text(json!({"event_type": "interaction.connect", "id": id}).to_string().into())).await.map_err(|e| e.to_string())?;
    on_event(Event::Status("live".into()));
    let mut sources = std::collections::HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut reconnect = false;
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if stop.load(Ordering::Relaxed) {
                    let _ = tx.send(Message::Close(None)).await;
                    return Ok(false);
                }
                // усе, що назбирав мікрофон; якщо нічого або мікрофон вимкнено, тиша (захист від простою)
                let chunks: Vec<Vec<u8>> = { let a = audio.lock().unwrap(); a.try_iter().collect() };
                let mute = muted.load(Ordering::Relaxed);
                let frames: Vec<&[u8]> = if chunks.is_empty() || mute { vec![&SILENCE[..]] } else { chunks.iter().map(|c| c.as_slice()).collect() };
                for f in frames {
                    let m = json!({"event_type": "input.audio.append", "data": base64::engine::general_purpose::STANDARD.encode(f)});
                    tx.send(Message::Text(m.to_string().into())).await.map_err(|e| e.to_string())?;
                }
            }
            msg = rx.next() => {
                let Some(msg) = msg else { return Ok(reconnect) };
                match msg.map_err(|e| e.to_string())? {
                    Message::Text(t) => {
                        let (ev, pcm, rc) = parse(&t, &mut sources);
                        if let Some(p) = pcm { play(&p); }
                        if rc { reconnect = true; }
                        match ev {
                            Some(Event::Ended) => { on_event(Event::Status("ended".into())); return Ok(false); }
                            Some(Event::Error(e)) => return Err(e),
                            Some(e) => on_event(e),
                            None => {}
                        }
                    }
                    Message::Close(_) => return Ok(reconnect),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instruction_and_body() {
        let o = Opts { role: "interpreter".into(), source_lang: "en".into(), target_lang: "uk".into(), backchannel: "high".into(),
                       interruption: "low".into(), context: "- \"solar panel\" → \"сонячна панель\"".into(), search: true,
                       language: "uk-UA".into(), thinking: "minimal".into(), ..Default::default() };
        let s = system_instruction(&o);
        assert!(s.contains("between English and Ukrainian"), "{s}");
        assert!(s.ends_with("Backchannel: HIGH\nInterruption: LOW"));
        assert!(s.contains("сонячна панель"));
        let b = create_body(&o);
        assert_eq!(b["model"], DEFAULT_MODEL);
        assert_eq!(b["store"], false);
        assert_eq!(b["generation_config"]["thinking_level"], "medium", "minimal is rejected by Duplex");
        assert_eq!(b["generation_config"]["speech_config"][0], json!({"voice": "Fola", "language": "uk-UA"}));
        assert_eq!(b["tools"][0]["type"], "google_search");
        let custom = Opts { role: "custom".into(), instruction: "Be a pirate.".into(), ..Default::default() };
        assert!(system_instruction(&custom).starts_with("Be a pirate."));
    }

    #[test]
    fn parses_events() {
        let mut src = std::collections::HashMap::new();
        let (e, pcm, _) = parse(r#"{"event_type":"output.audio.append","data":"AAECAw=="}"#, &mut src);
        assert!(e.is_none());
        assert_eq!(pcm.unwrap(), vec![0, 1, 2, 3]);
        parse(r#"{"event_type":"output.transcript.start","transcript_id":"t1","source":"user"}"#, &mut src);
        assert!(parse(r#"{"event_type":"output.transcript.delta","transcript_id":"t1","text":"hel","transcription_type":"interim"}"#, &mut src).0.is_none());
        let (e, _, _) = parse(r#"{"event_type":"output.transcript.delta","transcript_id":"t1","text":"hello","transcription_type":"final"}"#, &mut src);
        assert_eq!(e, Some(Event::Transcript { id: "t1".into(), source: "user".into(), text: "hello".into(), done: false }));
        let (e, _, _) = parse(r#"{"event_type":"output.transcript.stop","transcript_id":"t1"}"#, &mut src);
        assert_eq!(e, Some(Event::Transcript { id: "t1".into(), source: "user".into(), text: String::new(), done: true }));
        assert_eq!(parse(r#"{"event_type":"interaction.status_update","status":"idle"}"#, &mut src).0, Some(Event::Idle));
        assert!(parse(r#"{"event_type":"interaction.requires_reconnection"}"#, &mut src).2);
        assert_eq!(parse(r#"{"event_type":"error","error":{"code":400,"message":"bad"}}"#, &mut src).0, Some(Event::Error("bad".into())));
        assert_eq!(interaction_id(&json!({"id": "abc"})).as_deref(), Some("abc"));
        assert_eq!(interaction_id(&json!({"name": "interactions/xyz"})).as_deref(), Some("xyz"));
    }

    /// Повний цикл з підставним сервером: створення, з'єднання, звук і тиша, відповідь, перепідключення.
    #[test]
    fn session_with_fake_server_and_reconnect() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::Mutex;
        let rest = crate::testutil::serve(Arc::new(|req: &str, body: &str| {
            assert!(req.starts_with("POST /v1beta/interactions"), "{req}");
            let v: Value = serde_json::from_str(body).unwrap();
            assert_eq!(v["model"], "m");
            (200, json!({"id": "i-1"}).to_string())
        }));
        // WebSocket: перше з'єднання просить перепідключитися, друге відповідає звуком і завершується
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let ws_url = format!("ws://{}/live", l.local_addr().unwrap());
        let conns = Arc::new(AtomicUsize::new(0));
        let got_audio = Arc::new(AtomicUsize::new(0));
        let (c2, g2) = (conns.clone(), got_audio.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let n = c2.fetch_add(1, Ordering::SeqCst);
                let g = g2.clone();
                std::thread::spawn(move || {
                    let mut ws = tokio_tungstenite::tungstenite::accept(s).unwrap();
                    let first: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
                    assert_eq!(first, json!({"event_type": "interaction.connect", "id": "i-1"}));
                    for _ in 0..3 {
                        let m: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
                        assert_eq!(m["event_type"], "input.audio.append");
                        g.fetch_add(1, Ordering::SeqCst);
                    }
                    if n == 0 {
                        ws.send(Message::Text(json!({"event_type": "interaction.requires_reconnection"}).to_string().into())).unwrap();
                        let _ = ws.close(None);
                        let _ = ws.flush();
                        return;
                    }
                    for m in [json!({"event_type": "output.transcript.start", "transcript_id": "a", "source": "model"}),
                              json!({"event_type": "output.transcript.delta", "transcript_id": "a", "text": "Hi there", "transcription_type": "final"}),
                              json!({"event_type": "output.audio.append", "data": base64::engine::general_purpose::STANDARD.encode([1u8, 0, 2, 0])}),
                              json!({"event_type": "interaction.status_update", "status": "idle"}),
                              json!({"event_type": "interaction.status_update", "status": "completed"})] {
                        ws.send(Message::Text(m.to_string().into())).unwrap();
                    }
                    let _ = ws.read();
                });
            }
        });
        let events = Arc::new(Mutex::new(vec![]));
        let played = Arc::new(Mutex::new(vec![]));
        let (e2, p2) = (events.clone(), played.clone());
        let (atx, arx) = mpsc::sync_channel::<Vec<u8>>(8);
        atx.send(vec![1u8; 3200]).unwrap();
        let o = Opts { model: "m".into(), ..Default::default() };
        run_blocking(o, "k".into(), rest, ws_url, arx, Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)),
                     Arc::new(move |pcm: &[u8]| p2.lock().unwrap().extend_from_slice(pcm)),
                     Arc::new(move |e| e2.lock().unwrap().push(e)));
        let ev = events.lock().unwrap().clone();
        assert_eq!(conns.load(Ordering::SeqCst), 2, "{ev:?}");
        assert!(got_audio.load(Ordering::SeqCst) >= 6);
        assert!(ev.contains(&Event::Transcript { id: "a".into(), source: "model".into(), text: "Hi there".into(), done: false }), "{ev:?}");
        assert!(ev.contains(&Event::Idle));
        assert_eq!(ev.last(), Some(&Event::Ended));
        assert_eq!(*played.lock().unwrap(), vec![1u8, 0, 2, 0]);
    }
}
