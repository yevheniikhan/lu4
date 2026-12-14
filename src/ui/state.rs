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
use chrono::NaiveDateTime;
use crate::schedule::{self, Due};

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
    /// паралельна зворотна сесія: її метрики, стан і чиї проміжні рядки зараз показано
    pub metrics_rev: Option<Metrics>,
    pub running_rev: bool,
    pub partial_rev: [bool; 2],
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
            metrics_rev: None,
            running_rev: false,
            partial_rev: [false, false],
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
    /// паралельна зворотна сесія (обидва напрямки одночасно)
    pub ctrl_rev: Controller,
    /// запис наради без перекладу
    pub meeting: Mutex<Option<crate::meeting::Recorder>>,
    /// записаний файл наради, який сторінка транскрипції має взяти в роботу
    pub meeting_done: Mutex<Option<std::path::PathBuf>>,
    pub dialogue: Arc<Mutex<DialogueStore>>,
    pub secrets: Arc<Secrets>,
    pub restart_pending: AtomicBool,
    pub ctx: OnceLock<egui::Context>,
    /// Коли користувач натиснув «Старт» (зміна напрямку й ротація з'єднань не скидають; потрібно для таймера).
    pub run_origin: Mutex<Option<NaiveDateTime>>,
    pub timer: Mutex<TimerView>,
}

/// Що показати про таймер в інтерфейсі.
#[derive(Clone, Default, PartialEq)]
pub struct TimerView {
    pub stop_at: Option<NaiveDateTime>,
    pub next_start: Option<NaiveDateTime>,
}

impl Shared {
    pub fn new(s: Settings) -> Arc<Self> {
        let root = s.output_dir.clone();
        let ctrl = Controller::new();
        let ctrl_rev = Controller::linked(&ctrl);
        Arc::new(Self {
            settings: Mutex::new(s),
            live: Mutex::new(Live::default()),
            ctrl, ctrl_rev,
            meeting: Mutex::new(None),
            meeting_done: Mutex::new(None),
            dialogue: Arc::new(Mutex::new(DialogueStore::new(root))),
            secrets: Arc::new(Secrets::new()),
            restart_pending: AtomicBool::new(false),
            ctx: OnceLock::new(),
            run_origin: Mutex::new(None),
            timer: Mutex::new(TimerView::default()),
        })
    }

    /// Перемальовування головного вікна (запити об'єднуються, не частіше ~30 разів на секунду).
    /// Вікна субтитрів і панелі оновлюють себе самі зі свого коду: запит на перемальовування дочірнього
    /// вікна з іншого потоку може прийти між кадрами, і тоді egui створює порожнє вікно «egui window».
    pub fn repaint_all(&self) {
        if let Some(c) = self.ctx.get() {
            c.request_repaint_after_for(std::time::Duration::from_millis(33), egui::ViewportId::ROOT);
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
        self.ctrl.is_running() || self.ctrl_rev.is_running()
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
        let base = self.settings.lock().unwrap().clone();
        if base.parallel_reverse {
            return self.start_parallel(base);
        }
        let s = base.effective();
        if let Some(err) = self.precheck(&s) {
            self.status(err, Level::Error);
            return;
        }
        self.run_origin.lock().unwrap().get_or_insert_with(|| chrono::Local::now().naive_local());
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

    /// Обидва напрямки одночасно: дві незалежні сесії, що пишуть в один діалог.
    fn start_parallel(&self, base: Settings) {
        let (f, r) = base.parallel_pair();
        if let Some(err) = self.precheck(&f) {
            self.status(err, Level::Error);
            return;
        }
        self.run_origin.lock().unwrap().get_or_insert_with(|| chrono::Local::now().naive_local());
        {
            let mut live = self.live.lock().unwrap();
            live.starting = true;
            live.add_event_line(format!("{} ⇄ {} · {}", f.source_lang.to_uppercase(), f.target_lang.to_uppercase(),
                                        chrono::Local::now().format("%H:%M:%S")), false);
            live.set_status(tf("st.starting_both", &[&f.source_lang.to_uppercase(), &f.target_lang.to_uppercase()]), Level::Info);
        }
        self.ctrl.start(f, self.dialogue.clone(), self.secrets.clone(), None);
        self.ctrl.rev_mic.store(true, Ordering::Relaxed);
        self.ctrl_rev.start_linked(r, self.dialogue.clone(), self.secrets.clone(), None);
        self.repaint_all();
    }

    /// Запис наради (Ctrl+R): старт або зупинка; після зупинки файл передається на транскрипцію.
    pub fn toggle_meeting(&self) {
        let rec = self.meeting.lock().unwrap().take();
        match rec {
            Some(r) => {
                self.status(t("meet.stopping").into(), Level::Info);
                match r.stop() {
                    Ok(path) => {
                        let auto = self.settings.lock().unwrap().meet_auto;
                        self.status(tf("meet.saved", &[&path.display()]), Level::Ok);
                        if auto {
                            *self.meeting_done.lock().unwrap() = Some(path);
                        }
                    }
                    Err(e) => self.status(tf("meet.failed", &[&e]), Level::Error),
                }
            }
            None => {
                let s = self.settings.lock().unwrap().clone();
                match crate::meeting::Recorder::start(&s) {
                    Ok(r) => {
                        self.status(tf("meet.started", &[&r.others_name, &r.mic_name]), Level::Ok);
                        *self.meeting.lock().unwrap() = Some(r);
                    }
                    Err(e) => self.status(tf("meet.failed", &[&e]), Level::Error),
                }
            }
        }
        self.repaint_all();
    }

    /// Стан запису наради для інтерфейсу: тривалість (с) і рівні.
    pub fn meeting_info(&self) -> Option<(f64, (f32, f32))> {
        self.meeting.lock().unwrap().as_ref().map(|r| (r.elapsed(), r.levels()))
    }

    /// «Моя відповідь» (F7): паралельний переклад мого мікрофона в протилежний бік.
    /// Посеред розмови зворотна сесія додається до прямої без її перезапуску.
    pub fn toggle_mic_reply(&self) {
        let on = {
            let mut g = self.settings.lock().unwrap();
            g.parallel_reverse = !g.parallel_reverse;
            g.parallel_reverse
        };
        self.save_settings();
        let s = self.settings.lock().unwrap().clone();
        let e = s.parallel_pair().1;
        let (from, to) = (e.source_lang.to_uppercase(), e.target_lang.to_uppercase());
        if !self.ctrl.is_running() {
            self.status(if on { t("st.mic_armed").into() } else { t("st.mic_off").into() }, Level::Info);
            self.repaint_all();
            return;
        }
        if on {
            if s.is_reverse() {
                // зараз працює одна сесія у зворотному напрямку: перезапуск як пара «співрозмовник → я» + «я → співрозмовник»
                self.settings.lock().unwrap().direction = "forward".into();
                self.restart_pending.store(true, Ordering::Relaxed);
                self.ctrl.stop();
            } else {
                self.ctrl.rev_mic.store(true, Ordering::Relaxed);
                self.ctrl_rev.start_linked(e, self.dialogue.clone(), self.secrets.clone(), None);
            }
            self.status(tf("st.mic_on", &[&from, &to]), Level::Ok);
        } else {
            self.ctrl_rev.stop();
            self.ctrl.rev_mic.store(false, Ordering::Relaxed);
            self.status(t("st.mic_off").into(), Level::Info);
        }
        self.repaint_all();
    }

    pub fn stop(&self) {
        self.restart_pending.store(false, Ordering::Relaxed);
        self.ctrl.stop();
        self.ctrl_rev.stop();
        self.ctrl.rev_mic.store(false, Ordering::Relaxed);
        self.repaint_all();
    }

    pub fn toggle_run(&self) {
        if self.is_running() { self.stop() } else { self.start() }
    }

    pub fn toggle_direction(&self) {
        if self.settings.lock().unwrap().parallel_reverse {
            self.status(t("st.both_active").into(), Level::Info);
            return;
        }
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
          + if live.running_rev { live.metrics_rev.as_ref().map(|m| m.cost).unwrap_or(0.0) } else { 0.0 }
    }
}

/// Потік, що переносить події контролера в спільний стан (працює незалежно від вікон).
pub fn spawn_pump(shared: Arc<Shared>, rx: std::sync::mpsc::Receiver<UiEvent>) {
    std::thread::Builder::new().name("ui-pump".into()).spawn(move || {
        while let Ok(ev) = rx.recv() {
            let mut restart = false;
            // порядок блокувань: settings -> live (ніколи навпаки)
            let reverse = shared.settings.lock().map(|s| s.is_reverse() && !s.parallel_reverse).unwrap_or(false);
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
                        live.partial_rev[i] = false;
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
                            if !restart {
                                *shared.run_origin.lock().unwrap() = None;
                                // основна сесія завершилась (кнопка, таймер, помилка): зворотна теж
                                shared.ctrl_rev.stop();
                                shared.ctrl.rev_mic.store(false, Ordering::Relaxed);
                            }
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

/// Потік подій паралельної зворотної сесії: рядки позначаються як зворотні, рівні й метрики окремо.
pub fn spawn_pump_rev(shared: Arc<Shared>, rx: std::sync::mpsc::Receiver<UiEvent>) {
    std::thread::Builder::new().name("ui-pump-rev".into()).spawn(move || {
        while let Ok(ev) = rx.recv() {
            {
                let mut live = shared.live.lock().unwrap();
                match ev {
                    UiEvent::Status(s, l) => live.set_status(format!("⇄ {s}"), l),
                    UiEvent::Log(s) => live.log(format!("⇄ {s}")),
                    UiEvent::Line { ch, text, wall, lang } => {
                        let i = if ch == Ch::Src { 0 } else { 1 };
                        let time = chrono::DateTime::from_timestamp(wall as i64, 0)
                            .map(|d| d.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()).unwrap_or_default();
                        live.lines[i].push_back(Line { time, lang, text: text.clone(), reverse: true, event: false });
                        while live.lines[i].len() > 4000 { live.lines[i].pop_front(); }
                        live.ov_lines[i].push_back(text);
                        while live.ov_lines[i].len() > 30 { live.ov_lines[i].pop_front(); }
                        live.ov_last_update = Instant::now();
                    }
                    UiEvent::Partial { ch, text } => {
                        // один рядок «зараз говорять» на панель: показуємо зворотний, лише поки він не порожній
                        let i = if ch == Ch::Src { 0 } else { 1 };
                        if !text.is_empty() {
                            live.ov_last_update = Instant::now();
                            live.partial_rev[i] = true;
                            live.partial[i] = text.clone();
                            live.ov_partial[i] = text;
                        } else if live.partial_rev[i] {
                            live.partial_rev[i] = false;
                            live.partial[i].clear();
                            live.ov_partial[i].clear();
                        }
                    }
                    UiEvent::Levels { .. } => {}
                    UiEvent::Metrics(m) => live.metrics_rev = Some(m),
                    UiEvent::State { running } => {
                        live.running_rev = running;
                        if !running {
                            live.metrics_rev = None;
                            // голос у віртуальному мікрофоні знову веде пряма сесія
                            if !shared.ctrl_rev.is_running() {
                                shared.ctrl.rev_mic.store(false, Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
            shared.repaint_all();
        }
    }).expect("pump thread");
}

/// Потік таймера: раз на секунду перевіряє автозапуск і автозупинку перекладу.
pub fn spawn_timer(shared: Arc<Shared>) {
    std::thread::Builder::new().name("timer".into()).spawn(move || {
        let mut armed: Option<NaiveDateTime> = None;
        let mut sig = String::new();
        let mut warned_for: Option<NaiveDateTime> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            let now = chrono::Local::now().naive_local();
            let s = shared.settings.lock().unwrap().clone();

            // автозапуск
            let new_sig = format!("{}|{}|{}", s.timer_start_enabled, s.timer_start_at.trim(), s.timer_start_repeat);
            if new_sig != sig {
                sig = new_sig;
                armed = schedule::next_start(now, &s);
            }
            if let Some(a) = armed {
                let due = schedule::start_due(a, now);
                if due != Due::NotYet {
                    let at = a.format("%H:%M").to_string();
                    if due == Due::Missed {
                        shared.status(tf("tmr.missed", &[&at]), Level::Warn);
                    } else if shared.is_running() {
                        shared.live.lock().unwrap().log(t("tmr.already"));
                    } else {
                        shared.live.lock().unwrap().log(t("tmr.started"));
                        shared.start();
                    }
                    if schedule::Repeat::from_code(&s.timer_start_repeat) == schedule::Repeat::Once {
                        shared.settings.lock().unwrap().timer_start_enabled = false;
                        shared.save_settings();
                        armed = None;
                        sig.clear();
                    } else {
                        armed = schedule::next_start(now, &s);
                    }
                }
            }

            // автозупинка
            let running = shared.is_running() || shared.live.lock().unwrap().running;
            let origin = *shared.run_origin.lock().unwrap();
            let stop_at = origin.filter(|_| running).and_then(|o| schedule::stop_deadline(o, &s));
            if let Some(d) = stop_at {
                let left = (d - now).num_seconds();
                if left <= 0 {
                    {
                        let mut live = shared.live.lock().unwrap();
                        live.add_event_line(format!("⏱ {} · {}", t("tmr.stopped"), chrono::Local::now().format("%H:%M:%S")), s.is_reverse());
                    }
                    shared.stop();
                    shared.status(t("tmr.stopped").into(), Level::Ok);
                } else if left <= schedule::STOP_WARN_S && warned_for != Some(d) {
                    warned_for = Some(d);
                    shared.status(tf("tmr.warn", &[&schedule::fmt_left(left)]), Level::Warn);
                }
            }

            let view = TimerView { stop_at, next_start: armed };
            let active = view.stop_at.is_some() || view.next_start.is_some();
            let changed = {
                let mut v = shared.timer.lock().unwrap();
                let c = *v != view;
                *v = view;
                c
            };
            if active || changed {
                shared.repaint_all();
            }
        }
    }).expect("timer thread");
}
