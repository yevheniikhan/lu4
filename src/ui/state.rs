//! Спільний стан застосунку: налаштування, живі дані сесії, дії (старт/стоп/напрямок).
//! Дії доступні з будь-якого вікна (головного, субтитрів, панелі), навіть коли головне згорнуте.
use crate::config::*;
use crate::controller::{Controller, Metrics, UiEvent};
use crate::gemini::{Ch, Level};
use crate::i18n::{t, tf};
use crate::secrets::Secrets;
use crate::transcript::DialogueStore;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

pub const OVERLAY_ID: &str = "strila-subtitles";
pub const PANEL_ID: &str = "strila-panel";

#[derive(Clone)]
pub struct Line {
    pub time: String,
    pub lang: String,
    pub text: String,
    pub reverse: bool,
    pub event: bool,
}

pub struct Live {
    pub status: (String, Level),
    pub logs: VecDeque<String>,
    pub lines: [VecDeque<Line>; 2],
    pub partial: [String; 2],
    pub ov_lines: [VecDeque<String>; 2],
    pub ov_partial: [String; 2],
    pub ov_last_update: Instant,
    pub metrics: Option<Metrics>,
    pub levels: (f32, f32),
    pub running: bool,
    pub starting: bool,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            status: (t("app.ready").into(), Level::Info),
            logs: VecDeque::new(),
            lines: [VecDeque::new(), VecDeque::new()],
            partial: [String::new(), String::new()],
            ov_lines: [VecDeque::new(), VecDeque::new()],
            ov_partial: [String::new(), String::new()],
            ov_last_update: Instant::now(),
            metrics: None,
            levels: (-120.0, -120.0),
            running: false,
            starting: false,
        }
    }
}

impl Live {
    pub fn log(&mut self, s: impl Into<String>) {
        let s = format!("{} {}", chrono::Local::now().format("%H:%M:%S"), s.into());
        self.logs.push_back(s);
        while self.logs.len() > 3000 {
            self.logs.pop_front();
        }
    }
    pub fn set_status(&mut self, s: String, l: Level) {
        if l != Level::Info {
            self.log(s.clone());
        }
        self.status = (s, l);
    }
    pub fn add_event_line(&mut self, text: String, reverse: bool) {
        for i in 0..2 {
            self.lines[i].push_back(Line { time: String::new(), lang: String::new(), text: text.clone(), reverse, event: true });
        }
    }
    pub fn clear_text(&mut self) {
        for i in 0..2 {
            self.lines[i].clear();
            self.partial[i].clear();
            self.ov_lines[i].clear();
            self.ov_partial[i].clear();
        }
    }
}

pub struct Shared {
    pub settings: Mutex<Settings>,
    pub live: Mutex<Live>,
    pub ctrl: Controller,
    pub dialogue: Arc<Mutex<DialogueStore>>,
    pub secrets: Arc<Secrets>,
    pub restart_pending: AtomicBool,
    pub ctx: OnceLock<egui::Context>,
}

impl Shared {
    pub fn new(s: Settings) -> Arc<Self> {
        let root = s.output_dir.clone();
        Arc::new(Self {
            settings: Mutex::new(s),
            live: Mutex::new(Live::default()),
            ctrl: Controller::new(),
            dialogue: Arc::new(Mutex::new(DialogueStore::new(root))),
            secrets: Arc::new(Secrets::new()),
            restart_pending: AtomicBool::new(false),
            ctx: OnceLock::new(),
        })
    }

    /// Перемальовування всіх вікон. Запити об'єднуються (не частіше ~30 разів на секунду), щоб потік
    /// подій від перекладу не перевантажував інтерфейс.
    pub fn repaint_all(&self) {
        if let Some(c) = self.ctx.get() {
            let d = std::time::Duration::from_millis(33);
            c.request_repaint_after(d);
            c.request_repaint_after_for(d, egui::ViewportId::from_hash_of(OVERLAY_ID));
            c.request_repaint_after_for(d, egui::ViewportId::from_hash_of(PANEL_ID));
        }
    }

    pub fn status(&self, s: String, l: Level) {
        self.live.lock().unwrap().set_status(s, l);
        self.repaint_all();
    }

    pub fn save_settings(&self) {
        let s = self.settings.lock().unwrap().clone();
        if let Err(e) = s.save() {
            log::warn!("Не вдалося зберегти налаштування: {e}");
        }
    }

    pub fn is_running(&self) -> bool {
        self.ctrl.is_running()
    }

    /// Перевірка перед стартом. Повертає текст помилки для користувача.
    fn precheck(&self, s: &Settings) -> Option<String> {
        match s.backend.as_str() {
            BACKEND_GEMINI_KEY if self.secrets.get(crate::secrets::GEMINI_KEY).is_empty() => Some(t("conn.need_key").into()),
            BACKEND_VERTEX_EXPRESS if self.secrets.get(crate::secrets::VERTEX_KEY).is_empty() => Some(t("conn.need_key").into()),
            _ => {
                if s.input_kind == "file" && !std::path::Path::new(&s.input_file).exists() {
                    Some(t("err.no_file").into())
                } else {
                    None
                }
            }
        }
    }

    pub fn start(&self) {
        if self.is_running() {
            return;
        }
        self.save_settings();
        let s = self.settings.lock().unwrap().effective();
        if let Some(err) = self.precheck(&s) {
            self.status(err, Level::Error);
            return;
        }
        {
            let mut live = self.live.lock().unwrap();
            live.starting = true;
            live.add_event_line(format!("{} → {} · {}", s.source_lang.to_uppercase(), s.target_lang.to_uppercase(),
                                        chrono::Local::now().format("%H:%M:%S")), s.is_reverse());
            live.set_status(tf("st.starting", &[&s.source_lang.to_uppercase(), &s.target_lang.to_uppercase()]), Level::Info);
        }
        self.ctrl.start(s, self.dialogue.clone(), self.secrets.clone(), None);
        self.repaint_all();
    }

    pub fn stop(&self) {
        self.restart_pending.store(false, Ordering::Relaxed);
        self.ctrl.stop();
        self.repaint_all();
    }

    pub fn toggle_run(&self) {
        if self.is_running() { self.stop() } else { self.start() }
    }

    pub fn toggle_direction(&self) {
        let e = {
            let mut s = self.settings.lock().unwrap();
            s.direction = if s.is_reverse() { "forward".into() } else { "reverse".into() };
            s.effective()
        };
        if self.is_running() {
            self.restart_pending.store(true, Ordering::Relaxed);
            self.ctrl.stop();
            self.status(tf("st.switching", &[&e.source_lang.to_uppercase(), &e.target_lang.to_uppercase()]), Level::Warn);
        } else {
            self.status(tf("st.direction", &[&e.source_lang.to_uppercase(), &e.target_lang.to_uppercase()]), Level::Ok);
        }
    }

    pub fn toggle_pause(&self) {
        let p = !self.ctrl.paused.load(Ordering::Relaxed);
        self.ctrl.set_paused(p);
        self.repaint_all();
    }

    pub fn toggle_voice(&self) {
        let v = {
            let mut s = self.settings.lock().unwrap();
            s.voice_enabled = !s.voice_enabled;
            s.voice_enabled
        };
        self.ctrl.voice.store(v, Ordering::Relaxed);
        self.repaint_all();
    }

    pub fn dialogue_cost(&self) -> f64 {
        let d = self.dialogue.lock().unwrap().cost;
        let live = self.live.lock().unwrap();
        d + if live.running { live.metrics.as_ref().map(|m| m.cost).unwrap_or(0.0) } else { 0.0 }
    }
}

/// Потік, що переносить події контролера в спільний стан (працює незалежно від вікон).
pub fn spawn_pump(shared: Arc<Shared>, rx: std::sync::mpsc::Receiver<UiEvent>) {
    std::thread::Builder::new().name("ui-pump".into()).spawn(move || {
        while let Ok(ev) = rx.recv() {
            let mut restart = false;
            // порядок блокувань: settings -> live (ніколи навпаки)
            let reverse = shared.settings.lock().map(|s| s.is_reverse()).unwrap_or(false);
            {
                let mut live = shared.live.lock().unwrap();
                match ev {
                    UiEvent::Status(s, l) => live.set_status(s, l),
                    UiEvent::Log(s) => live.log(s),
                    UiEvent::Line { ch, text, wall, lang } => {
                        let i = if ch == Ch::Src { 0 } else { 1 };
                        let time = chrono::DateTime::from_timestamp(wall as i64, 0)
                            .map(|d| d.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()).unwrap_or_default();
                        live.lines[i].push_back(Line { time, lang, text: text.clone(), reverse, event: false });
                        while live.lines[i].len() > 4000 { live.lines[i].pop_front(); }
                        live.ov_lines[i].push_back(text);
                        while live.ov_lines[i].len() > 30 { live.ov_lines[i].pop_front(); }
                        live.ov_last_update = Instant::now();
                    }
                    UiEvent::Partial { ch, text } => {
                        let i = if ch == Ch::Src { 0 } else { 1 };
                        if !text.is_empty() { live.ov_last_update = Instant::now(); }
                        live.partial[i] = text.clone();
                        live.ov_partial[i] = text;
                    }
                    UiEvent::Levels { input, output } => live.levels = (input, output),
                    UiEvent::Metrics(m) => live.metrics = Some(m),
                    UiEvent::State { running } => {
                        live.running = running;
                        live.starting = false;
                        if !running {
                            live.metrics = None;
                            live.levels = (-120.0, -120.0);
                            restart = shared.restart_pending.swap(false, Ordering::Relaxed);
                        }
                    }
                }
            }
            if restart {
                std::thread::sleep(std::time::Duration::from_millis(150));
                shared.start();
            }
            shared.repaint_all();
        }
    }).expect("pump thread");
}
