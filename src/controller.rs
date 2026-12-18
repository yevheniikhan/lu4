//! Сесія перекладу: звук -> Gemini -> голос/субтитри/діалог. Окремий потік із власним runtime tokio.
use crate::audio::{self, AudioChunk, FileInput, Player, WavRecorder};
use crate::config::*;
use crate::gemini::{self, Ch, Ctx, Engine, EngineEvent, Level, StatsInner};
use crate::i18n::{t, tf};
use crate::secrets::Secrets;
use crate::transcript::{instant_to_unix, DialogueStore, LineAssembler};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub elapsed: f64,
    pub conn_age: f64,
    pub conn_label: String,
    pub reconnects: u32,
    pub in_backlog: f32,
    pub out_backlog: f32,
    pub cost: f64,
}

pub enum UiEvent {
    Status(String, Level),
    Log(String),
    Line { ch: Ch, text: String, wall: f64, lang: String },
    Partial { ch: Ch, text: String },
    Levels { input: f32, output: f32 },
    Metrics(Metrics),
    State { running: bool },
}

pub struct Controller {
    rx: Mutex<Option<Receiver<UiEvent>>>,
    tx: Sender<UiEvent>,
    pub running: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub voice: Arc<AtomicBool>,
    pub volumes: Arc<Mutex<Volumes>>,
    pub repaint: Arc<Mutex<Option<egui::Context>>>,
    /// працює паралельна зворотна сесія: мій живий голос у віртуальному мікрофоні тоді веде вона,
    /// а пряма сесія свій приглушує, щоб голос не звучав двічі
    pub rev_mic: Arc<AtomicBool>,
}

impl Controller {
    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            rx: Mutex::new(Some(rx)), tx,
            running: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
            voice: Arc::new(AtomicBool::new(true)),
            volumes: Arc::new(Mutex::new(Volumes::default())),
            repaint: Arc::new(Mutex::new(None)),
            rev_mic: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Приймач подій (забирається один раз потоком-насосом інтерфейсу).
    pub fn take_rx(&self) -> Receiver<UiEvent> {
        self.rx.lock().unwrap().take().expect("receiver already taken")
    }

    /// Другий контролер для паралельної зворотної сесії: власні з'єднання й події,
    /// але спільні пауза, голос, гучності й вікно.
    pub fn linked(main: &Controller) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            rx: Mutex::new(Some(rx)), tx,
            running: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
            paused: main.paused.clone(),
            voice: main.voice.clone(),
            volumes: main.volumes.clone(),
            repaint: main.repaint.clone(),
            rev_mic: main.rev_mic.clone(),
        }
    }

    #[allow(dead_code)]
    pub fn sender(&self) -> Sender<UiEvent> {
        self.tx.clone()
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn set_paused(&self, p: bool) {
        self.paused.store(p, Ordering::Relaxed);
        if self.is_running() {
            let _ = self.tx.send(UiEvent::Status(t(if p { "st.paused" } else { "st.resumed" }).into(),
                                                 if p { Level::Warn } else { Level::Ok }));
        }
    }

    pub fn start(&self, s: Settings, dialogue: Arc<Mutex<DialogueStore>>, secrets: Arc<Secrets>,
                 endpoint: Option<gemini::EndpointFn>) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop.store(false, Ordering::Relaxed);
        self.paused.store(false, Ordering::Relaxed);
        self.voice.store(s.voice_enabled, Ordering::Relaxed);
        *self.volumes.lock().unwrap() = Volumes::from(&s);
        self.launch(s, dialogue, secrets, endpoint);
    }

    /// Запуск паралельної сесії, що ділить паузу, голос і гучності з основною (див. [`Controller::linked`]).
    pub fn start_linked(&self, s: Settings, dialogue: Arc<Mutex<DialogueStore>>, secrets: Arc<Secrets>,
                        endpoint: Option<gemini::EndpointFn>) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop.store(false, Ordering::Relaxed);
        self.launch(s, dialogue, secrets, endpoint);
    }

    fn launch(&self, s: Settings, dialogue: Arc<Mutex<DialogueStore>>, secrets: Arc<Secrets>,
              endpoint: Option<gemini::EndpointFn>) {
        let (mqtt, errs) = crate::mqtt::Hub::start(&s, &secrets);
        for e in errs {
            let _ = self.tx.send(UiEvent::Status(tf("st.mqtt_err", &[&e]), Level::Warn));
        }
        mqtt.state(true, &format!("{}>{}", s.source_lang, s.target_lang));
        let sess = Session {
            s, dialogue, secrets, endpoint, mqtt,
            tx: self.tx.clone(),
            stop: self.stop.clone(),
            paused: self.paused.clone(),
            voice: self.voice.clone(),
            volumes: self.volumes.clone(),
            repaint: self.repaint.clone(),
            rev_mic: self.rev_mic.clone(),
        };
        let running = self.running.clone();
        let tx = self.tx.clone();
        let repaint = self.repaint.clone();
        let name = if sess.s.is_reverse() { "session-rev" } else { "session" };
        let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
            match rt {
                Ok(rt) => {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rt.block_on(sess.run())));
                    if r.is_err() {
                        let _ = tx.send(UiEvent::Status("panic (див. лог)".into(), Level::Error));
                    }
                }
                Err(e) => {
                    let _ = tx.send(UiEvent::Status(format!("tokio: {e}"), Level::Error));
                }
            }
            running.store(false, Ordering::SeqCst);
            let _ = tx.send(UiEvent::State { running: false });
            if let Some(c) = repaint.lock().unwrap().as_ref() {
                c.request_repaint_of(egui::ViewportId::ROOT);
            }
        });
    }
}

/// Гучності, які можна змінювати під час роботи.
#[derive(Clone, Copy, Debug)]
pub struct Volumes {
    pub out: f32,
    pub monitor: f32,
    pub vmic: f32,
    pub own: f32,
    pub own_reverse: f32,
    pub duck: bool,
    /// оригінал через STRILA: голос і фон
    pub pass_voice: f32,
    pub pass_bg: f32,
    /// звук ПК, крім STRILA: гучність інших програм, поки звучить переклад
    pub sys_duck: f32,
}

impl Default for Volumes {
    fn default() -> Self {
        Volumes { out: 1.0, monitor: 0.7, vmic: 1.0, own: 1.0, own_reverse: 0.0, duck: true, pass_voice: 0.0, pass_bg: 1.0, sys_duck: 0.2 }
    }
}

impl From<&Settings> for Volumes {
    fn from(s: &Settings) -> Self {
        Volumes { out: s.output_volume, monitor: s.monitor_volume, vmic: s.vmic_volume, own: s.vmic_own_volume,
                  own_reverse: s.vmic_own_reverse, duck: s.vmic_duck, pass_voice: s.pass_voice, pass_bg: s.pass_bg,
                  sys_duck: s.sys_duck_level }
    }
}

struct Session {
    s: Settings,
    dialogue: Arc<Mutex<DialogueStore>>,
    secrets: Arc<Secrets>,
    endpoint: Option<gemini::EndpointFn>,
    tx: Sender<UiEvent>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    voice: Arc<AtomicBool>,
    volumes: Arc<Mutex<Volumes>>,
    repaint: Arc<Mutex<Option<egui::Context>>>,
    mqtt: crate::mqtt::Hub,
    rev_mic: Arc<AtomicBool>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.mqtt.state(false, &format!("{}>{}", self.s.source_lang, self.s.target_lang));
    }
}

enum InputHandle {
    Stream(#[allow(dead_code)] audio::AudioStream),
    File(FileInput),
    System(#[allow(dead_code)] crate::winmix::SystemCapture),
}

impl Session {
    fn ui(&self, e: UiEvent) {
        if !self.mqtt.is_empty() {
            let m = &self.mqtt;
            let dir = format!("{}>{}", self.s.source_lang, self.s.target_lang);
            match &e {
                UiEvent::Line { ch, text, wall, lang } => m.line(*ch == Ch::Src, false, lang, &dir, text, *wall),
                UiEvent::Partial { ch, text } if self.s.mqtt_partials && !text.is_empty() => {
                    let lang = if *ch == Ch::Src { &self.s.source_lang } else { &self.s.target_lang };
                    m.line(*ch == Ch::Src, true, lang, &dir, text, crate::transcript::now_unix());
                }
                _ => {}
            }
        }
        if let UiEvent::Status(s, l) = &e {
            match l {
                Level::Error => log::error!("СТАТУС: {s}"),
                Level::Warn => log::warn!("СТАТУС: {s}"),
                _ => log::info!("СТАТУС: {s}"),
            }
        }
        let _ = self.tx.send(e);
    }

    fn repaint(&self) {
        if let Some(c) = self.repaint.lock().unwrap().as_ref() {
            c.request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    async fn run(self) {
        let s = self.s.clone();
        let t0 = Instant::now();
        log::info!("СТАРТ сесії {} → {}, спосіб {}, вхід {}:{}", s.source_lang, s.target_lang, s.backend, s.input_kind,
                   if s.input_kind == "file" { &s.input_file } else if s.input_kind == "loopback" { &s.loopback_device } else { &s.input_device });
        // ---------- виходи
        let mut streams: Vec<audio::AudioStream> = Vec::new();
        let mut players: Vec<Player> = Vec::new();
        let mut extra_inputs: Vec<audio::AudioStream> = Vec::new();
        for (dev, vol, name) in [(&s.output_device, s.output_volume, "out"), (&s.monitor_device, s.monitor_volume, "monitor")] {
            if dev == DEV_NONE || dev == DEV_SAME {
                continue;
            }
            match audio::start_player(dev, vol, s.max_voice_backlog_s, name) {
                Ok((st, p)) => {
                    self.ui(UiEvent::Log(format!("{name}: {}, {} Hz", p.0.device_name, p.0.rate)));
                    streams.push(st);
                    players.push(p);
                }
                Err(e) => self.ui(UiEvent::Status(format!("{name}: {e}"), Level::Warn)),
            }
        }
        // ---------- віртуальний мікрофон
        let mut own_player: Option<Player> = None;
        if s.vmic_enabled {
            let outputs = audio::list_output_devices();
            let dev = if s.vmic_device.trim().is_empty() { audio::find_virtual_cable(&outputs) } else { Some(s.vmic_device.clone()) };
            match dev {
                None => self.ui(UiEvent::Status(t("vmic.no_cable").into(), Level::Warn)),
                Some(dev) => {
                    let route = s.vmic_route == "both" || s.is_reverse();
                    let same_as_out = players.iter().any(|p| p.0.name == "out" && p.0.device_name == dev);
                    if route && !same_as_out {
                        match audio::start_player(&dev, s.vmic_volume, s.max_voice_backlog_s, "vmic") {
                            Ok((st, p)) => {
                                self.ui(UiEvent::Log(format!("vmic: {}, {} Hz", p.0.device_name, p.0.rate)));
                                streams.push(st);
                                players.push(p);
                            }
                            Err(e) => self.ui(UiEvent::Status(format!("vmic: {e}"), Level::Warn)),
                        }
                    }
                    if s.vmic_own_voice {
                        // мій живий голос: окремий захват мікрофона → той самий кабель (WASAPI змішує потоки)
                        match audio::start_player(&dev, s.vmic_own_volume, 0.3, "vmic_own") {
                            Ok((st, p)) => {
                                let feed = p.clone();
                                let sink: audio::ChunkSink = Arc::new(move |c| { feed.feed_pcm16(&c.pcm, 16000); });
                                let mic = if s.vmic_own_device == DEV_SAME { DEV_DEFAULT.to_string() } else { s.vmic_own_device.clone() };
                                match audio::start_input(&mic, false, "mix", 0.0, sink, None) {
                                    Ok((ist, name)) => {
                                        self.ui(UiEvent::Log(format!("vmic_own: {name} → {}", p.0.device_name)));
                                        streams.push(st);
                                        extra_inputs.push(ist);
                                        own_player = Some(p);
                                    }
                                    Err(e) => self.ui(UiEvent::Status(format!("vmic mic: {e}"), Level::Warn)),
                                }
                            }
                            Err(e) => self.ui(UiEvent::Status(format!("vmic: {e}"), Level::Warn)),
                        }
                    }
                    if route || own_player.is_some() {
                        self.ui(UiEvent::Status(tf("vmic.active", &[&dev.replace("Input", "Output")]), Level::Ok));
                    }
                }
            }
        }
        // ---------- діалог і записи
        let direction = format!("{}>{}", s.source_lang, s.target_lang);
        let (folder, session_no) = {
            let mut d = self.dialogue.lock().unwrap();
            d.root = s.output_dir.clone().into();
            let f = d.ensure().ok();
            (f, d.session_start(&s.source_lang, &s.target_lang))
        };
        let rec_in = if s.record_input_wav {
            folder.as_ref().and_then(|f| WavRecorder::create(&f.join(format!("session{session_no:02}_input_16k.wav")), 16000).ok())
        } else { None };
        let rec_out = if s.record_output_wav {
            folder.as_ref().and_then(|f| WavRecorder::create(&f.join(format!("session{session_no:02}_translation_24k.wav")), 24000).ok())
        } else { None };

        // ---------- окреме розпізнавання оригіналу із заданою мовою входу
        // (модель перекладу сама вгадує мову й плутає схожі: українську записує російською чи сербською)
        let (src_ev_tx, mut src_ev_rx) = tokio::sync::mpsc::unbounded_channel::<crate::livetx::Event>();
        let mut src_asr: Option<Arc<dyn crate::livetx::Feeder>> = if s.src_asr && self.endpoint.is_none() {
            let (s2, sec) = (s.clone(), self.secrets.clone());
            let ep: Arc<dyn Fn(&str) -> Result<gemini::Endpoint, String> + Send + Sync> = Arc::new(move |model: &str| {
                let mut x = s2.clone();
                x.model = model.to_string();
                gemini::build_endpoint(&x, &sec).map_err(|e| e.to_string())
            });
            let on: crate::livetx::OnEvent = Arc::new(move |ev| { let _ = src_ev_tx.send(ev); });
            let tx = self.tx.clone();
            let status: crate::livetx::OnStatus = Arc::new(move |m, l| { let _ = tx.send(UiEvent::Status(m, l)); });
            match crate::livetx::GeminiLive::start(ep, vec![crate::langs::locale(&s.source_lang)], t0, on, status) {
                Ok(g) => {
                    self.ui(UiEvent::Log(tf("st.src_asr", &[&crate::langs::label(&s.source_lang)])));
                    Some(Arc::new(g))
                }
                Err(e) => {
                    self.ui(UiEvent::Status(tf("live.failed", &[&e]), Level::Warn));
                    None
                }
            }
        } else { None };
        let src_external = src_asr.is_some();

        // ---------- вхід
        let (raw_tx, mut raw_rx) = tokio::sync::mpsc::unbounded_channel::<AudioChunk>();
        let agc = s.agc_enabled.then(|| Mutex::new(audio::Agc::new(s.agc_target_db, s.agc_max_gain_db)));
        let ui_tx = self.tx.clone();
        let sink: audio::ChunkSink = Arc::new(move |mut c| {
            if let Some(a) = &agc {
                if a.lock().unwrap().process_chunk(&mut c) {
                    log::warn!("СТАТУС: {}", t("st.quiet_input"));
                    let _ = ui_tx.send(UiEvent::Status(t("st.quiet_input").into(), Level::Warn));
                }
            }
            let _ = raw_tx.send(c);
        });
        // звук ПК, крім STRILA: приглушення інших програм, поки звучить переклад
        let sys_duck = (s.input_kind == "system" && s.sys_duck_mode != "off").then(crate::winmix::Duck::new);
        if let Some(d) = &sys_duck {
            // переклад може звучати в навушниках, у віртуальному мікрофоні або на виході контролю
            let outs: Vec<Player> = players.iter().filter(|p| matches!(p.0.name.as_str(), "out" | "vmic" | "monitor")).cloned().collect();
            if outs.is_empty() {
                log::warn!("Приглушення: немає виходу з голосом перекладу, режим «поки звучить переклад» не спрацює");
                d.set_target(crate::winmix::duck_target(&s.sys_duck_mode, s.sys_duck_level, false));
            } else {
                d.follow(outs, &s.sys_duck_mode, s.sys_duck_level, self.paused.clone());
            }
        }
        // ---------- оригінал через STRILA: голос прибирає DeepFilterNet, фон грає на вихід перекладу
        let pass_gains = crate::voicefx::Gains::new(s.pass_voice, s.pass_bg);
        let mut passthrough: Option<crate::voicefx::Passthrough> = None;
        if s.pass_enabled && s.input_kind != "system" {
            let dev = if s.output_device == DEV_NONE || s.output_device == DEV_SAME { DEV_DEFAULT.to_string() } else { s.output_device.clone() };
            match audio::start_player(&dev, 1.0, 0.5, "original") {
                Ok((st, p)) => match crate::voicefx::Passthrough::start(p.clone(), pass_gains.clone()) {
                    Ok(pt) => {
                        let what = if pt.model.is_empty() { t("pass.no_model").to_string() } else { pt.model.to_string() };
                        self.ui(UiEvent::Log(format!("original → {} ({what})", p.0.device_name)));
                        if pt.model.is_empty() { self.ui(UiEvent::Status(t("pass.no_model").into(), Level::Warn)); }
                        streams.push(st);
                        passthrough = Some(pt);
                    }
                    Err(e) => self.ui(UiEvent::Status(format!("original: {e}"), Level::Warn)),
                },
                Err(e) => self.ui(UiEvent::Status(format!("original: {e}"), Level::Warn)),
            }
        }
        let tap = passthrough.as_ref().map(|p| p.tap());
        let input = match s.input_kind.as_str() {
            "file" => {
                let src_player = if s.file_play_source && tap.is_none() {
                    let dev = if s.monitor_device != DEV_NONE && s.monitor_device != DEV_SAME { s.monitor_device.clone() } else { DEV_DEFAULT.to_string() };
                    match audio::start_player(&dev, s.file_source_volume, 0.0, "source") {
                        Ok((st, p)) => { streams.push(st); Some(p) }
                        Err(e) => { log::warn!("source player: {e}"); None }
                    }
                } else { None };
                FileInput::start(s.input_file.clone(), s.file_loop, s.input_channel.clone(), s.input_gain_db, sink, src_player, tap.clone())
                    .map(|f| (InputHandle::File(f), s.input_file.clone()))
            }
            "loopback" => audio::start_input(&s.loopback_device, true, &s.input_channel, s.input_gain_db, sink, tap.clone())
                .map(|(st, n)| (InputHandle::Stream(st), n)),
            "system" => crate::winmix::start(&s.input_channel, s.input_gain_db, sink, sys_duck.clone())
                .map(|(c, n)| (InputHandle::System(c), n)),
            _ => audio::start_input(&s.input_device, false, &s.input_channel, s.input_gain_db, sink, tap.clone())
                .map(|(st, n)| (InputHandle::Stream(st), n)),
        };
        let (input, input_name) = match input {
            Ok(x) => x,
            Err(e) => {
                self.ui(UiEvent::Status(tf("st.start_failed", &[&e]), Level::Error));
                let mut d = self.dialogue.lock().unwrap();
                d.session_end(session_no, 0.0, t0.elapsed().as_secs_f64(), 0);
                return;
            }
        };
        self.ui(UiEvent::Log(format!("{} → {} · {}: {}", s.source_lang.to_uppercase(), s.target_lang.to_uppercase(), s.input_kind, input_name)));
        self.ui(UiEvent::State { running: true });

        // ---------- рушій
        let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel::<EngineEvent>();
        let (eng_tx, eng_rx) = tokio::sync::mpsc::unbounded_channel::<AudioChunk>();
        let stats = Arc::new(Mutex::new(StatsInner::default()));
        let ctx = Ctx { ev: ev_tx, stats: stats.clone(), stop: self.stop.clone(), paused: self.paused.clone(),
                        handle: Arc::new(Mutex::new(None)) };
        let endpoint = self.endpoint.clone().unwrap_or_else(|| {
            let s2 = s.clone();
            let sec = self.secrets.clone();
            Arc::new(move || gemini::build_endpoint(&s2, &sec))
        });
        let engine = Engine::new(s.clone(), endpoint, ctx);
        let mut eng_task = tokio::spawn(engine.run(eng_rx));

        // ---------- головний цикл
        let mut asm = [LineAssembler::new(s.max_line_chars, s.line_timeout_s), LineAssembler::new(s.max_line_chars, s.line_timeout_s)];
        let langs = [s.source_lang.clone(), s.target_lang.clone()];
        let mut last_preview = [String::new(), String::new()];
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        let mut n_tick: u64 = 0;
        let mut in_level = -120.0f32;
        let mut chunks: u64 = 0;
        let mut last_signal = Instant::now();
        let mut warned = false;
        let mut eng_done = false;

        // мову оригіналу визначає модель (вхід розпізнається автоматично): рядок підписується фактичною мовою,
        // а не мовою з налаштувань; без коду від моделі мову вгадуємо за письмом
        let mut src_detected: Option<String> = None;
        let finish_lines = |this: &Session, ch: Ch, lines: Vec<crate::transcript::FinishedLine>, detected: &Option<String>| {
            for l in lines {
                let (ws, we) = (instant_to_unix(l.start), instant_to_unix(l.end));
                let lang = if ch == Ch::Src {
                    gemini::guess_lang(&l.text, &langs[0], &langs[1]).or_else(|| detected.clone()).unwrap_or_else(|| langs[0].clone())
                } else { langs[1].clone() };
                this.dialogue.lock().unwrap().add(ch == Ch::Src, &lang, &l.text, ws, we, &direction);
                this.ui(UiEvent::Line { ch, text: l.text, wall: ws, lang });
            }
        };

        loop {
            tokio::select! {
                c = raw_rx.recv() => {
                    if let Some(c) = c {
                        chunks += 1;
                        in_level = c.level_db;
                        if c.level_db > -75.0 { last_signal = Instant::now(); }
                        if let Some(r) = &rec_in { r.write(&c.pcm); }
                        if !self.paused.load(Ordering::Relaxed) {
                            if let Some(f) = &src_asr { f.feed(0, &c); }
                            let _ = eng_tx.send(c);
                        }
                    }
                }
                ev = ev_rx.recv() => {
                    match ev {
                        // оригінал іде від окремого розпізнавача: текст входу від моделі перекладу не показуємо
                        Some(EngineEvent::Text(Ch::Src, _)) if src_external => {}
                        Some(EngineEvent::Text(ch, text)) => {
                            let i = if ch == Ch::Src { 0 } else { 1 };
                            let lines = asm[i].add(&text);
                            finish_lines(&self, ch, lines, &src_detected);
                            let p = asm[i].preview();
                            if p != last_preview[i] { last_preview[i] = p.clone(); self.ui(UiEvent::Partial { ch, text: p }); }
                            self.repaint();
                        }
                        Some(EngineEvent::Audio(a, rate)) => {
                            if let Some(r) = &rec_out { r.write(&a); }
                            if self.voice.load(Ordering::Relaxed) {
                                for p in &players {
                                    if let Some(sec) = p.feed_pcm16(&a, rate) {
                                        self.ui(UiEvent::Log(tf("st.voice_drop", &[&format!("{sec:.1}")])));
                                    }
                                }
                            }
                        }
                        Some(EngineEvent::Lang(l)) => src_detected = Some(l),
                        Some(EngineEvent::Status(m, l)) => { self.ui(UiEvent::Status(m, l)); self.repaint(); }
                        Some(EngineEvent::Log(m)) => self.ui(UiEvent::Log(m)),
                        None => {}
                    }
                }
                ev = src_ev_rx.recv(), if src_external => {
                    if let Some(ev) = ev {
                        match ev.kind {
                            crate::livetx::Kind::Partial => {
                                if ev.text != last_preview[0] { last_preview[0] = ev.text.clone(); self.ui(UiEvent::Partial { ch: Ch::Src, text: ev.text }); }
                            }
                            crate::livetx::Kind::Final if !ev.text.trim().is_empty() => {
                                let wall = instant_to_unix(t0) + ev.start;
                                let lang = s.source_lang.clone();
                                self.dialogue.lock().unwrap().add(true, &lang, &ev.text, wall, instant_to_unix(t0) + ev.end, &direction);
                                last_preview[0].clear();
                                self.ui(UiEvent::Partial { ch: Ch::Src, text: String::new() });
                                self.ui(UiEvent::Line { ch: Ch::Src, text: ev.text, wall, lang });
                            }
                            _ => {}
                        }
                        self.repaint();
                    }
                }
                r = &mut eng_task, if !eng_done => {
                    eng_done = true;
                    match r {
                        Ok(Err(e)) => self.ui(UiEvent::Status(tf("st.fatal", &[&e]), Level::Error)),
                        Err(e) => self.ui(UiEvent::Status(format!("engine: {e}"), Level::Error)),
                        Ok(Ok(())) => {}
                    }
                    self.stop.store(true, Ordering::Relaxed);
                }
                _ = tick.tick() => {
                    n_tick += 1;
                    for (i, ch) in [(0usize, Ch::Src), (1, Ch::Tgt)] {
                        let lines = asm[i].tick();
                        finish_lines(&self, ch, lines, &src_detected);
                        let p = asm[i].preview();
                        if p != last_preview[i] { last_preview[i] = p.clone(); self.ui(UiEvent::Partial { ch, text: p }); }
                    }
                    let v = *self.volumes.lock().unwrap();
                    pass_gains.set(v.pass_voice, v.pass_bg);
                    if let Some(d) = &sys_duck { d.set_level(v.sys_duck); }
                    for p in &players {
                        p.set_volume(match p.0.name.as_str() { "out" => v.out, "vmic" => v.vmic, _ => v.monitor });
                    }
                    if let Some(own) = &own_player {
                        let paused = self.paused.load(Ordering::Relaxed);
                        let mut g = if s.is_reverse() && !paused { v.own * v.own_reverse } else { v.own };
                        if !s.is_reverse() && self.rev_mic.load(Ordering::Relaxed) { g = 0.0; }
                        let tr_playing = players.iter().any(|p| (p.0.name == "vmic" || p.0.name == "out") && p.level_db() > -45.0);
                        if v.duck && tr_playing && !paused { g *= 0.25; }
                        own.set_volume(g);
                    }
                    if !self.voice.load(Ordering::Relaxed) { for p in &players { p.clear(); } }
                    let out_db = players.iter().map(|p| p.level_db()).fold(-120.0f32, f32::max);
                    self.ui(UiEvent::Levels { input: in_level, output: out_db });
                    // сторож тиші
                    if !self.paused.load(Ordering::Relaxed) && t0.elapsed().as_secs() > 6 {
                        let desc = format!("{}: {}", s.input_kind, input_name);
                        let msg = if chunks == 0 {
                            Some(tf("st.no_input", &[&desc]))
                        } else if last_signal.elapsed().as_secs() > 10 {
                            Some(tf("st.silence", &[&last_signal.elapsed().as_secs(), &desc, &format!("{in_level:.0}")]))
                        } else { None };
                        match (msg, warned) {
                            (Some(m), false) => { warned = true; self.ui(UiEvent::Status(m, Level::Warn)); }
                            (None, true) => { warned = false; self.ui(UiEvent::Status(t("st.input_ok").into(), Level::Ok)); }
                            _ => {}
                        }
                    }
                    if let InputHandle::File(f) = &input {
                        if let Some(e) = f.error.lock().unwrap().take() { self.ui(UiEvent::Status(e, Level::Error)); }
                        if f.finished.load(Ordering::Relaxed) {
                            self.ui(UiEvent::Status(t("st.file_done").into(), Level::Ok));
                            self.stop.store(true, Ordering::Relaxed);
                        }
                    }
                    if n_tick % 4 == 0 {
                        let st = stats.lock().unwrap();
                        let m = Metrics {
                            elapsed: t0.elapsed().as_secs_f64(),
                            conn_age: st.conn_started.map(|c| c.elapsed().as_secs_f64()).unwrap_or(0.0),
                            conn_label: st.conn_label.clone(),
                            reconnects: st.reconnects,
                            in_backlog: st.buffer_s,
                            out_backlog: players.iter().map(|p| p.backlog_s()).fold(0.0, f32::max),
                            cost: Engine::cost_usd(&st, &s),
                        };
                        if n_tick % 240 == 0 { log::info!("МЕТРИКИ: {m:?}"); }
                        drop(st);
                        self.ui(UiEvent::Metrics(m));
                    }
                    self.repaint();
                    if self.stop.load(Ordering::Relaxed) {
                        break;
                    }
                }
            }
        }
        // ---------- завершення
        self.stop.store(true, Ordering::Relaxed);
        if !eng_done {
            let _ = tokio::time::timeout(Duration::from_secs(8), &mut eng_task).await;
        }
        drop(input);
        // останні фрази окремого розпізнавача оригіналу
        if let Some(f) = src_asr.take() {
            let _ = tokio::task::spawn_blocking(move || f.finish()).await;
            while let Ok(ev) = src_ev_rx.try_recv() {
                if ev.kind == crate::livetx::Kind::Final && !ev.text.trim().is_empty() {
                    let wall = instant_to_unix(t0) + ev.start;
                    self.dialogue.lock().unwrap().add(true, &s.source_lang, &ev.text, wall, instant_to_unix(t0) + ev.end, &direction);
                    self.ui(UiEvent::Line { ch: Ch::Src, text: ev.text, wall, lang: s.source_lang.clone() });
                }
            }
        }
        for (i, ch) in [(0usize, Ch::Src), (1, Ch::Tgt)] {
            asm[i].set_volatile("");
            let lines = asm[i].flush();
            finish_lines(&self, ch, lines, &src_detected);
            self.ui(UiEvent::Partial { ch, text: String::new() });
        }
        drop(extra_inputs);
        drop(streams);
        for r in [&rec_in, &rec_out].into_iter().flatten() {
            r.close();
        }
        let (cost, reconnects) = {
            let st = stats.lock().unwrap();
            (Engine::cost_usd(&st, &s), st.reconnects)
        };
        let dur = t0.elapsed().as_secs_f64();
        {
            let mut d = self.dialogue.lock().unwrap();
            d.session_end(session_no, cost, dur, reconnects);
            d.export_all(&s.export_formats);
        }
        self.ui(UiEvent::Status(tf("st.stopped", &[&format!("{:.1}", dur / 60.0), &reconnects, &format!("{cost:.3}")]), Level::Info));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gemini::engine_tests::{fake_server, Behaviour};
    use crate::gemini::Endpoint;

    fn write_wav(path: &std::path::Path, secs: f32) {
        let spec = hound::WavSpec { channels: 2, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..(44100.0 * secs) as usize {
            let t = i as f32 / 44100.0;
            let on = (t * 0.5 * std::f32::consts::TAU).sin() > 0.0;
            let v = if on { (0.3 * (t * 220.0 * std::f32::consts::TAU).sin() * 32767.0) as i16 } else { 0 };
            w.write_sample(v).unwrap();
            w.write_sample(v).unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn session_two_directions_one_dialogue() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let dir = std::env::temp_dir().join(format!("strila_ctrl_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("in.wav");
        write_wav(&wav, 4.0);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let url = rt.block_on(fake_server(Arc::new(Behaviour::default())));
        let ep: gemini::EndpointFn = Arc::new(move || Ok(Endpoint { url: url.clone(), model_path: "models/t".into(), headers: vec![], label: "fake".into() }));
        let mut s = Settings::default();
        s.input_kind = "file".into();
        s.input_file = wav.display().to_string();
        s.file_play_source = false;
        s.output_device = DEV_NONE.into();
        s.monitor_device = DEV_NONE.into();
        s.output_dir = dir.display().to_string();
        s.record_input_wav = true;
        s.record_output_wav = true;
        s.rotate_soft_min = 100.0;
        s.rotate_hard_min = 100.0;
        let dialogue = Arc::new(Mutex::new(DialogueStore::new(&dir)));
        let secrets = Arc::new(Secrets::new());
        let c = Controller::new();
        let rx = c.take_rx();
        let mut types = std::collections::HashSet::new();
        for dirn in ["forward", "reverse"] {
            s.direction = dirn.into();
            c.start(s.effective(), dialogue.clone(), secrets.clone(), Some(ep.clone()));
            let t0 = Instant::now();
            loop {
                match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(UiEvent::State { running: false }) => break,
                    Ok(e) => { types.insert(match e { UiEvent::Line { .. } => "line", UiEvent::Metrics(_) => "metrics",
                        UiEvent::Levels { .. } => "levels", UiEvent::Partial { .. } => "partial", UiEvent::Status(..) => "status",
                        UiEvent::Log(_) => "log", UiEvent::State { .. } => "state" }); }
                    Err(_) => {}
                }
                assert!(t0.elapsed() < Duration::from_secs(30), "timeout");
            }
        }
        for k in ["line", "metrics", "levels", "partial", "state"] { assert!(types.contains(k), "{types:?}"); }
        let d = dialogue.lock().unwrap();
        let folder = d.folder.clone().unwrap();
        for f in ["dialogue.txt", "dialogue.jsonl", "dialogue.html", "dialogue.md", "translation.srt",
                  "session01_input_16k.wav", "session02_translation_24k.wav"] {
            assert!(folder.join(f).exists(), "{f} missing");
        }
        let dirs: std::collections::HashSet<_> = d.entries.iter().filter(|e| e.kind != crate::transcript::Kind::Event).map(|e| e.dir.clone()).collect();
        assert_eq!(dirs.len(), 2, "{dirs:?}");
        assert_eq!(d.sessions, 2);
        assert!(d.cost > 0.0);
        drop(d);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn parallel_sessions_share_dialogue_and_controls() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let dir = std::env::temp_dir().join(format!("strila_par_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("in.wav");
        write_wav(&wav, 4.0);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let url = rt.block_on(fake_server(Arc::new(Behaviour::default())));
        let ep: gemini::EndpointFn = Arc::new(move || Ok(Endpoint { url: url.clone(), model_path: "models/t".into(), headers: vec![], label: "fake".into() }));
        let mut s = Settings::default();
        s.input_kind = "file".into();
        s.input_file = wav.display().to_string();
        s.reverse_input_device = DEV_SAME.into();
        s.output_device = DEV_NONE.into();
        s.monitor_device = DEV_NONE.into();
        s.output_dir = dir.display().to_string();
        s.rotate_soft_min = 100.0;
        s.rotate_hard_min = 100.0;
        let (f, mut r) = s.parallel_pair();
        // у тесті немає мікрофона: зворотна сесія теж читає файл
        r.input_kind = "file".into();
        r.input_file = wav.display().to_string();
        let dialogue = Arc::new(Mutex::new(DialogueStore::new(&dir)));
        let secrets = Arc::new(Secrets::new());
        let a = Controller::new();
        let b = Controller::linked(&a);
        let (ra, rb) = (a.take_rx(), b.take_rx());
        a.start(f, dialogue.clone(), secrets.clone(), Some(ep.clone()));
        b.start_linked(r, dialogue.clone(), secrets.clone(), Some(ep.clone()));
        assert!(a.is_running() && b.is_running());
        a.set_paused(true);
        assert!(b.paused.load(Ordering::Relaxed), "pause is shared");
        a.set_paused(false);
        let t0 = Instant::now();
        let (mut da, mut db) = (false, false);
        while !(da && db) {
            if let Ok(UiEvent::State { running: false }) = ra.recv_timeout(Duration::from_millis(50)) { da = true; }
            if let Ok(UiEvent::State { running: false }) = rb.recv_timeout(Duration::from_millis(50)) { db = true; }
            assert!(t0.elapsed() < Duration::from_secs(40), "timeout");
        }
        let d = dialogue.lock().unwrap();
        let dirs: std::collections::HashSet<_> = d.entries.iter().filter(|e| e.kind != crate::transcript::Kind::Event).map(|e| e.dir.clone()).collect();
        assert_eq!(dirs.len(), 2, "{dirs:?}");
        assert_eq!(d.sessions, 2);
        drop(d);
        let _ = std::fs::remove_dir_all(dir);
    }
}
