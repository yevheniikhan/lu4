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
pub const SPEAK_ID: &str = "strila-speak";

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
    /// показ блоками: черга блоків по каналах, режим, параметри, рецензент
    pub pacer: [crate::cues::Pacer; 2],
    pub cue_last_push: [Instant; 2],
    pub sub_mode: String,
    pub cue_cfg: crate::cues::CueCfg,
    pub reviewer: Option<Arc<crate::review::Reviewer>>,
    /// автоглосарій рецензента (тема й терміни за контекстом)
    pub auto_glossary: String,
    pub metrics: Option<Metrics>,
    pub levels: (f32, f32),
    pub running: bool,
    pub starting: bool,
    /// паралельна зворотна сесія: її метрики, стан і чиї проміжні рядки зараз показано
    pub metrics_rev: Option<Metrics>,
    pub running_rev: bool,
    pub partial_rev: [bool; 2],
    /// панелі транскрипту показують нараду: зліва співрозмовники, справа я
    pub meeting_view: bool,
    /// іде живе розпізнавання наради
    pub meeting_live: bool,
    /// іде режим «лише субтитри»
    pub captions: bool,
}

impl Live {
    /// Готова фраза для накладки: у «живому» режимі одразу, у «блоках» у чергу блоків,
    /// у «рецензованих» спершу до рецензента (виправлене повертається в чергу блоків).
    pub fn final_line(&mut self, i: usize, text: String, lang: &str) {
        self.ov_lines[i].push_back(text.clone());
        while self.ov_lines[i].len() > 30 { self.ov_lines[i].pop_front(); }
        match self.sub_mode.as_str() {
            "reviewed" if self.reviewer.is_some() => {
                if let Some(r) = &self.reviewer { r.push(i, &text, lang); }
            }
            "blocks" | "reviewed" => {
                let cfg = self.cue_cfg.clone();
                self.pacer[i].push(&text, &cfg);
                self.cue_last_push[i] = Instant::now();
            }
            _ => {}
        }
    }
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
            pacer: Default::default(),
            cue_last_push: [Instant::now(), Instant::now()],
            sub_mode: "live".into(),
            cue_cfg: Default::default(),
            reviewer: None,
            auto_glossary: String::new(),
            metrics: None,
            levels: (-120.0, -120.0),
            running: false,
            starting: false,
            metrics_rev: None,
            running_rev: false,
            partial_rev: [false, false],
            meeting_view: false,
            meeting_live: false,
            captions: false,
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
            self.pacer[i].clear();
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
    /// записана нарада, яку сторінка транскрипції має взяти в роботу
    pub meeting_done: Mutex<Option<MeetingDone>>,
    /// репліки живого розпізнавання поточної наради
    pub meeting_segs: Mutex<Option<Arc<Mutex<Vec<crate::transcribe::Segment>>>>>,
    /// зупинка запису ще триває (зведення доріжок, останні фрази)
    pub meeting_busy: std::sync::atomic::AtomicBool,
    /// режим «лише субтитри»: живе розпізнавання без перекладу й без запису звуку
    pub captions: Mutex<Option<crate::meeting::Recorder>>,
    /// параметри поточного рецензента (щоб перезапускати лише при зміні)
    review_sig: Mutex<String>,
    /// свої терміни для рецензента (оновлюються без перезапуску)
    pub review_hints: Arc<Mutex<String>>,
    /// початок поточних субтитрів і лічильник витрат на ту мить
    pub cap_started: Mutex<Option<(Instant, f64)>>,
    /// «Написати й озвучити»
    pub speaker: crate::speak::Speaker,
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
            meeting_segs: Mutex::new(None),
            meeting_busy: Default::default(),
            captions: Mutex::new(None),
            review_sig: Mutex::new(String::new()),
            review_hints: Arc::new(Mutex::new(String::new())),
            cap_started: Mutex::new(None),
            speaker: Default::default(),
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
            live.meeting_view = false;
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
            live.meeting_view = false;
            live.add_event_line(format!("{} ⇄ {} · {}", f.source_lang.to_uppercase(), f.target_lang.to_uppercase(),
                                        chrono::Local::now().format("%H:%M:%S")), false);
            live.set_status(tf("st.starting_both", &[&f.source_lang.to_uppercase(), &f.target_lang.to_uppercase()]), Level::Info);
        }
        self.ctrl.start(f, self.dialogue.clone(), self.secrets.clone(), None);
        self.ctrl.rev_mic.store(true, Ordering::Relaxed);
        self.ctrl_rev.start_linked(r, self.dialogue.clone(), self.secrets.clone(), None);
        self.repaint_all();
    }

    /// Запис наради (Ctrl+Shift+R): старт або зупинка. Під час запису репліки розпізнаються наживо
    /// (Gemini Transcribe Live або Whisper), після зупинки з них робиться підсумок.
    pub fn toggle_meeting(self: &Arc<Self>) {
        if self.meeting_busy.load(Ordering::Relaxed) {
            return;
        }
        let rec = self.meeting.lock().unwrap().take();
        match rec {
            Some(r) => {
                self.meeting_busy.store(true, Ordering::Relaxed);
                self.status(t("meet.stopping").into(), Level::Info);
                let sh = self.clone();
                let segs = self.meeting_segs.lock().unwrap().take();
                std::thread::Builder::new().name("meeting-stop".into()).spawn(move || {
                    let folder = r.folder.clone();
                    let res = r.stop();
                    {
                        let mut live = sh.live.lock().unwrap();
                        live.partial = [String::new(), String::new()];
                        live.ov_partial = [String::new(), String::new()];
                        live.meeting_live = false;
                    }
                    match res {
                        Ok(path) => {
                            let auto = sh.settings.lock().unwrap().meet_auto;
                            sh.status(tf("meet.saved", &[&path.display()]), Level::Ok);
                            let live_tr = segs.map(|s| s.lock().unwrap().clone()).filter(|v| !v.is_empty()).map(|segments| {
                                let title = folder.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                crate::transcribe::Transcript { title: format!("Meeting {title}"), source: path.display().to_string(),
                                    duration_s: segments.last().map(|s| s.end).unwrap_or(0.0), timed: true, segments,
                                    ..Default::default() }
                            });
                            if let Some(tr) = &live_tr {
                                tr.save(&folder, "_live");
                            }
                            if auto {
                                *sh.meeting_done.lock().unwrap() = Some(MeetingDone { path, live: live_tr });
                            }
                        }
                        Err(e) => sh.status(tf("meet.failed", &[&e]), Level::Error),
                    }
                    sh.meeting_busy.store(false, Ordering::Relaxed);
                    sh.repaint_all();
                }).ok();
            }
            None => {
                if self.captions_on() {
                    self.status(t("meet.cap_busy").into(), Level::Warn);
                    return;
                }
                let s = self.settings.lock().unwrap().clone();
                let folder = crate::meeting::new_folder(std::path::Path::new(&s.output_dir));
                if let Err(e) = std::fs::create_dir_all(&folder) {
                    self.status(tf("meet.failed", &[&e.to_string()]), Level::Error);
                    return;
                }
                let t0 = std::time::Instant::now();
                let segs: Arc<Mutex<Vec<crate::transcribe::Segment>>> = Default::default();
                let files = Arc::new(LiveFiles::new(&folder));
                // текст наради показується в панелях транскрипту, якщо зараз не йде переклад
                let show = !self.ctrl.is_running();
                if show {
                    let mut live = self.live.lock().unwrap();
                    live.clear_text();
                    live.meeting_view = true;
                    live.add_event_line(format!("{} · {}", t("tog.meeting"), chrono::Local::now().format("%H:%M")), false);
                }
                self.live.lock().unwrap().meeting_live = true;
                let weak = Arc::downgrade(self);
                let (segs2, files2) = (segs.clone(), files.clone());
                let on: crate::livetx::OnEvent = Arc::new(move |ev| {
                    if let Some(sh) = weak.upgrade() {
                        sh.on_meeting_event(ev, &segs2, &files2);
                    }
                });
                let weak = Arc::downgrade(self);
                let status: crate::livetx::OnStatus = Arc::new(move |m, l| {
                    if let Some(sh) = weak.upgrade() { sh.status(m, l); }
                });
                let live = self.live_feeder(&s, &s.meet_live, t0, on, status);
                let has_live = live.is_some();
                match crate::meeting::Recorder::start(&s, folder, t0, live) {
                    Ok(r) => {
                        self.status(tf("meet.started", &[&r.others_name, &r.mic_name]), Level::Ok);
                        *self.meeting.lock().unwrap() = Some(r);
                        *self.meeting_segs.lock().unwrap() = if has_live { Some(segs) } else { None };
                    }
                    Err(e) => {
                        self.live.lock().unwrap().meeting_live = false;
                        self.status(tf("meet.failed", &[&e]), Level::Error);
                    }
                }
            }
        }
        self.repaint_all();
    }

    /// Живе розпізнавання (Gemini Transcribe Live або локальний Whisper) для наради й субтитрів.
    fn live_feeder(&self, s: &Settings, engine: &str, t0: Instant, on: crate::livetx::OnEvent, status: crate::livetx::OnStatus)
                   -> Option<Arc<dyn crate::livetx::Feeder>> {
        let lang: Option<String> = match s.trn_language.as_str() {
            "" | "auto" => None,
            l => Some(l.to_string()),
        };
        self.live_feeder_langs(s, engine, lang.into_iter().collect(), t0, on, status)
    }

    /// Те саме з явним переліком мов (порожній: мову визначає модель).
    fn live_feeder_langs(&self, s: &Settings, engine: &str, langs: Vec<String>, t0: Instant, on: crate::livetx::OnEvent,
                         status: crate::livetx::OnStatus) -> Option<Arc<dyn crate::livetx::Feeder>> {
        let lang = langs.first().cloned();
        match engine {
            "gemini" => {
                let (s2, secrets) = (s.clone(), self.secrets.clone());
                let ep: Arc<dyn Fn(&str) -> Result<crate::gemini::Endpoint, String> + Send + Sync> = Arc::new(move |model: &str| {
                    let mut x = s2.clone();
                    x.model = model.to_string();
                    crate::gemini::build_endpoint(&x, &secrets).map_err(|e| e.to_string())
                });
                let langs: Vec<String> = langs.iter().map(|l| crate::langs::locale(l)).collect();
                match crate::livetx::GeminiLive::start(ep, langs, t0, on, status) {
                    Ok(g) => Some(Arc::new(g)),
                    Err(e) => { self.status(tf("live.failed", &[&e]), Level::Warn); None }
                }
            }
            "whisper" => {
                let model = crate::whisper::model_path(&s.trn_whisper_model);
                let lang = lang.map(|l| crate::gemini::base_lang(&l));
                match crate::livetx::WhisperLive::start(model, lang, String::new(), t0, on, status) {
                    Ok(w) => Some(Arc::new(w)),
                    Err(e) => { self.status(tf("live.failed", &[&e]), Level::Warn); None }
                }
            }
            _ => None,
        }
    }

    /// «Лише субтитри» (Ctrl+Shift+C): показ і трансляція того, що говорять, без перекладу.
    /// Текст іде в транскрипт, на накладку й плаваючу панель, у MQTT; у теці лишаються TXT і SRT, звук не пишеться.
    pub fn toggle_captions(self: &Arc<Self>) {
        if let Some(r) = self.captions.lock().unwrap().take() {
            let sh = self.clone();
            let (dur, cost) = self.captions_meter();
            *self.cap_started.lock().unwrap() = None;
            std::thread::Builder::new().name("captions-stop".into()).spawn(move || {
                let res = r.stop();
                {
                    let mut live = sh.live.lock().unwrap();
                    live.partial = [String::new(), String::new()];
                    live.ov_partial = [String::new(), String::new()];
                    live.meeting_live = false;
                    live.captions = false;
                }
                match res {
                    Ok(folder) => sh.status(tf("cap.saved", &[&folder.display(), &fmt_dur(dur), &format!("{cost:.3}")]), Level::Ok),
                    Err(e) => sh.status(e, Level::Warn),
                }
                sh.repaint_all();
            }).ok();
            return;
        }
        if self.is_running() || self.meeting.lock().unwrap().is_some() {
            self.status(t("cap.busy").into(), Level::Warn);
            return;
        }
        let s = self.settings.lock().unwrap().clone();
        let engine = if s.cap_engine == "whisper" { "whisper" } else { "gemini" };
        if engine == "gemini" && self.precheck(&s).is_some() {
            self.status(t("conn.need_key").into(), Level::Error);
            return;
        }
        let folder = crate::meeting::new_folder(&std::path::Path::new(&s.output_dir).join("Captions"));
        if let Err(e) = std::fs::create_dir_all(&folder) {
            self.status(tf("meet.failed", &[&e.to_string()]), Level::Error);
            return;
        }
        let t0 = Instant::now();
        let files = Arc::new(LiveFiles::new(&folder));
        let (hub, errs) = crate::mqtt::Hub::start(&s, &self.secrets);
        for e in errs { self.status(tf("st.mqtt_err", &[&e]), Level::Warn); }
        hub.state(true, "captions");
        let mqtt = Arc::new(hub);
        {
            let mut live = self.live.lock().unwrap();
            live.clear_text();
            live.meeting_view = true;
            live.meeting_live = true;
            live.captions = true;
            live.add_event_line(format!("{} · {}", t("tog.captions"), chrono::Local::now().format("%H:%M")), false);
        }
        let weak = Arc::downgrade(self);
        let files2 = files.clone();
        let cap_lang = if s.cap_lang == "auto" { String::new() } else { s.cap_lang.clone() };
        let mqtt_partials = s.mqtt_partials;
        let on: crate::livetx::OnEvent = Arc::new(move |ev| {
            {
                // мова фрази: від розпізнавача, інакше задана мова субтитрів
                let lang = if ev.lang.is_empty() { cap_lang.clone() } else { crate::gemini::base_lang(&ev.lang) };
                let partial = ev.kind == crate::livetx::Kind::Partial;
                if (!partial || !ev.text.is_empty()) && (!partial || mqtt_partials) {
                    mqtt.line(true, partial, &lang, if ev.ch == 0 { "main" } else { "me" }, &ev.text, crate::transcript::now_unix());
                }
            }
            if let Some(sh) = weak.upgrade() {
                let segs = Mutex::new(Vec::new());
                sh.on_meeting_event(ev, &segs, &files2);
            }
        });
        let weak = Arc::downgrade(self);
        let status: crate::livetx::OnStatus = Arc::new(move |m, l| {
            if let Some(sh) = weak.upgrade() { sh.status(m, l); }
        });
        let langs: Vec<String> = [s.cap_lang.clone(), s.cap_lang2.clone()].into_iter()
            .filter(|l| !l.is_empty() && l != "auto").collect();
        let Some(live) = self.live_feeder_langs(&s, engine, langs, t0, on, status) else {
            let mut l = self.live.lock().unwrap();
            l.meeting_live = false;
            l.captions = false;
            return;
        };
        let channels = match s.cap_source.as_str() { "me" => [false, true], "both" => [true, true], _ => [true, false] };
        // «основне джерело» субтитрів: те саме, що на сторінці «Аудіо» (мікрофон, звук ПК чи вихід)
        let mut rs = s.clone();
        match s.input_kind.as_str() {
            "system" => rs.meet_source = "system".into(),
            "loopback" => { rs.meet_source = "device".into(); rs.meet_device = s.loopback_device.clone(); }
            _ => { rs.meet_source = "device".into(); rs.meet_device = s.input_device.clone(); }
        }
        match crate::meeting::Recorder::start_with(&rs, folder, t0, Some(live), channels, false, s.input_gain_db) {
            Ok(r) => {
                self.status(tf("cap.started", &[&if channels[0] { r.others_name.clone() } else { r.mic_name.clone() }]), Level::Ok);
                *self.captions.lock().unwrap() = Some(r);
                *self.cap_started.lock().unwrap() = Some((Instant::now(), crate::costs::total()));
            }
            Err(e) => {
                let mut l = self.live.lock().unwrap();
                l.meeting_live = false;
                l.captions = false;
                drop(l);
                self.status(tf("meet.failed", &[&e]), Level::Error);
            }
        }
        self.repaint_all();
    }

    /// Режим показу субтитрів і рецензент: викликається щокадру, перезапускає рецензента лише при зміні.
    pub fn sync_subtitles(self: &Arc<Self>, s: &Settings) {
        let cfg = crate::cues::CueCfg { line_chars: s.cue_chars as usize, cps: s.cue_cps, ..Default::default() };
        let want = s.overlay_mode == "reviewed";
        let key = if want { self.secrets.get(crate::secrets::GEMINI_KEY) } else { String::new() };
        let sig = if want && !key.is_empty() {
            format!("{}|{}|{}|{}|{}", s.rev_model, s.rev_search, s.rev_delay_s, s.mqtt_enabled || s.mqtt2_enabled, key.len())
        } else { String::new() };
        let changed = *self.review_sig.lock().unwrap() != sig;
        let reviewer = if changed && !sig.is_empty() {
            let (hub, errs) = crate::mqtt::Hub::start_suffixed(s, &self.secrets, "-rev");
            for e in errs { self.status(tf("st.mqtt_err", &[&e]), Level::Warn); }
            let weak = Arc::downgrade(self);
            let out: crate::review::OnOut = Arc::new(move |ch, text, lang, fixes| {
                hub.reviewed(&lang, &text, crate::transcript::now_unix());
                if let Some(sh) = weak.upgrade() {
                    let mut live = sh.live.lock().unwrap();
                    for (a, b) in &fixes { live.log(tf("rev.fixed", &[a, b])); }
                    let cfg = live.cue_cfg.clone();
                    live.pacer[ch].push(&text, &cfg);
                    live.cue_last_push[ch] = Instant::now();
                    live.ov_last_update = Instant::now();
                    drop(live);
                    sh.repaint_all();
                }
            });
            let o = crate::review::Opts { key, model: s.rev_model.clone(), search: s.rev_search, delay_s: s.rev_delay_s };
            let weak = Arc::downgrade(self);
            let on_gl: crate::review::OnGlossary = Arc::new(move |g| {
                if let Some(sh) = weak.upgrade() {
                    let mut live = sh.live.lock().unwrap();
                    live.log(tf("rev.glossary", &[&g.replace('\n', " · ")]));
                    live.auto_glossary = g;
                }
            });
            Some(Arc::new(crate::review::Reviewer::start(o, self.review_hints.clone(), out, Some(on_gl))))
        } else { None };
        let mut live = self.live.lock().unwrap();
        // свої терміни й автоглосарій зміщують розпізнавання: словник Gemini Live і підказка Whisper
        {
            let mut h = self.review_hints.lock().unwrap();
            if *h != s.rev_hints { *h = s.rev_hints.clone(); }
        }
        let mut terms = if s.cap_vocab { crate::livetx::split_terms(&s.rev_hints) } else { vec![] };
        for t in crate::livetx::split_terms(&live.auto_glossary).into_iter().filter(|_| s.cap_vocab) {
            if !terms.iter().any(|x| x.eq_ignore_ascii_case(&t)) { terms.push(t); }
        }
        if crate::livetx::set_vocabulary(terms.clone()) {
            crate::livetx::set_live_prompt(&terms.join(", "));
        }
        if live.sub_mode != s.overlay_mode {
            for p in live.pacer.iter_mut() { p.clear(); }
            live.sub_mode = s.overlay_mode.clone();
        }
        live.cue_cfg = cfg;
        if changed {
            live.reviewer = reviewer;
            *self.review_sig.lock().unwrap() = sig;
        }
    }

    /// Тривалість поточних субтитрів (с) і їхня вартість (USD, розпізнавання й рецензент).
    pub fn captions_meter(&self) -> (f64, f64) {
        match *self.cap_started.lock().unwrap() {
            Some((t, c)) => (t.elapsed().as_secs_f64(), crate::costs::total() - c),
            None => (0.0, 0.0),
        }
    }

    pub fn captions_on(&self) -> bool {
        self.captions.lock().unwrap().is_some()
    }

    /// Репліка живого розпізнавання наради: у файли, у підсумковий транскрипт і на екран.
    fn on_meeting_event(&self, ev: crate::livetx::Event, segs: &Mutex<Vec<crate::transcribe::Segment>>, files: &LiveFiles) {
        let who = if ev.ch == 0 { t("meet.others") } else { t("meet.me") };
        if ev.kind == crate::livetx::Kind::Final {
            segs.lock().unwrap().push(crate::transcribe::Segment { start: ev.start, end: ev.end, speaker: who.to_string(), text: ev.text.clone() });
            files.append(ev.start, ev.end, who, &ev.text);
        }
        {
            let mut live = self.live.lock().unwrap();
            if !live.meeting_view {
                return; // іде переклад: текст наради лише у файлах
            }
            let i = ev.ch.min(1);
            match ev.kind {
                crate::livetx::Kind::Partial => {
                    live.partial[i] = ev.text.clone();
                    live.ov_partial[i] = ev.text;
                }
                crate::livetx::Kind::Final => {
                    live.partial[i].clear();
                    live.ov_partial[i].clear();
                    let time = chrono::Local::now().format("%H:%M:%S").to_string();
                    let lang = ev.lang.split('-').next().unwrap_or("").to_string();
                    live.lines[i].push_back(Line { time, lang: lang.clone(), text: ev.text.clone(), reverse: i == 1, event: false });
                    while live.lines[i].len() > 4000 { live.lines[i].pop_front(); }
                    live.final_line(i, ev.text, &lang);
                }
            }
            live.ov_last_update = Instant::now();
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

    /// Перезапуск поточної розмови з новими налаштуваннями (модель, мови).
    pub fn restart_running(&self) {
        if !self.is_running() || self.restart_pending.load(Ordering::Relaxed) {
            return;
        }
        self.save_settings();
        self.ctrl_rev.stop();
        self.restart_pending.store(true, Ordering::Relaxed);
        self.ctrl.stop();
        self.status(t("st.restart_settings").into(), Level::Warn);
    }

    pub fn toggle_direction(&self) {
        if self.settings.lock().unwrap().parallel_reverse {
            // обидва напрямки: міняємо мови місцями (моя ⇄ співрозмовника) і перезапускаємо обидві сесії
            let (a, b) = {
                let mut s = self.settings.lock().unwrap();
                let s = &mut *s;
                std::mem::swap(&mut s.source_lang, &mut s.target_lang);
                (s.source_lang.to_uppercase(), s.target_lang.to_uppercase())
            };
            self.save_settings();
            if self.is_running() {
                self.ctrl_rev.stop();
                self.restart_pending.store(true, Ordering::Relaxed);
                self.ctrl.stop();
                self.status(tf("st.switching_both", &[&a, &b]), Level::Warn);
            } else {
                self.status(tf("st.direction_both", &[&a, &b]), Level::Ok);
            }
            self.repaint_all();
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

/// «1:05:09» з секунд.
fn fmt_dur(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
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
                        live.lines[i].push_back(Line { time, lang: lang.clone(), text: text.clone(), reverse, event: false });
                        while live.lines[i].len() > 4000 { live.lines[i].pop_front(); }
                        live.final_line(i, text, &lang);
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
                // зворотна сесія має встигнути закритись, інакше пара не перезапуститься
                let t = Instant::now();
                while shared.ctrl_rev.is_running() && t.elapsed().as_secs() < 10 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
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
                        live.lines[i].push_back(Line { time, lang: lang.clone(), text: text.clone(), reverse: true, event: false });
                        while live.lines[i].len() > 4000 { live.lines[i].pop_front(); }
                        live.final_line(i, text, &lang);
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

/// Нарада, записана й готова до транскрипції чи підсумку.
pub struct MeetingDone {
    pub path: std::path::PathBuf,
    /// транскрипт, розпізнаний наживо під час запису (якщо було живе розпізнавання)
    pub live: Option<crate::transcribe::Transcript>,
}

/// Файли живого транскрипту наради, що доповнюються після кожної репліки:
/// live_transcript.txt (час, хто, текст) і live_subtitles.srt.
pub struct LiveFiles {
    inner: Mutex<Option<(std::fs::File, std::fs::File, usize)>>,
}

impl LiveFiles {
    pub fn new(folder: &std::path::Path) -> Self {
        let open = |n: &str| std::fs::OpenOptions::new().create(true).append(true).open(folder.join(n));
        let inner = match (open("live_transcript.txt"), open("live_subtitles.srt")) {
            (Ok(a), Ok(b)) => Some((a, b, 0)),
            _ => None,
        };
        Self { inner: Mutex::new(inner) }
    }

    pub fn append(&self, start: f64, end: f64, who: &str, text: &str) {
        use std::io::Write;
        let mut g = self.inner.lock().unwrap();
        let Some((txt, srt, n)) = g.as_mut() else { return };
        *n += 1;
        let _ = writeln!(txt, "[{}] {who}: {text}", crate::transcribe::hms(start));
        let _ = writeln!(srt, "{n}\n{} --> {}\n{who}: {text}\n", srt_time(start), srt_time(end.max(start + 0.5)));
        let _ = txt.flush();
        let _ = srt.flush();
    }
}

fn srt_time(t: f64) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}
