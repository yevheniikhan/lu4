//! Головне вікно STRILA: тулбар, транскрипт у центрі, інспектор налаштувань праворуч, рядок стану внизу.
pub mod fonts;
pub mod overlay;
pub mod state;
mod duplex_page;
mod speak_page;
mod speak_widget;
mod transcribe_page;
pub mod widgets;

use crate::audio;
use crate::config::*;
use crate::gemini::{self, Level};
use crate::i18n::{self, set_lang, t, tf, Lang};
use crate::logging;
use crate::secrets::{GEMINI_KEY, VERTEX_KEY};
use egui::{Align2, Color32, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use overlay::{fmt_hms, rotation_text};
use state::Shared;
use std::sync::Arc;
use std::time::Duration;
use widgets::*;

/// Вибір мови: увесь перелік видно (висока прокрутка), підпис «UK · Українська».
pub(crate) fn lang_combo(ui: &mut egui::Ui, id: &str, value: &mut String) {
    lang_combo_opt(ui, id, value, None);
}

/// Що відправляти на брокер: усе, оригінал, переклад або лише одну мову.
fn mqtt_filter_combo(ui: &mut egui::Ui, id: &str, value: &mut String) {
    let fixed = [("all", t("mq.f_all")), ("orig", t("mq.f_orig")), ("tr", t("mq.f_tr"))];
    let shown = fixed.iter().find(|(k, _)| *k == value.as_str()).map(|(_, l)| l.to_string())
        .unwrap_or_else(|| tf("mq.f_lang", &[&crate::langs::label(value)]));
    egui::ComboBox::from_id_salt(id).width(220.0).height(420.0).selected_text(shown).show_ui(ui, |ui| {
        for (k, l) in fixed { ui.selectable_value(value, k.to_string(), l); }
        ui.separator();
        for l in crate::langs::ALL {
            ui.selectable_value(value, l.0.to_string(), tf("mq.f_lang", &[&crate::langs::label(l.0)]));
        }
    });
}

/// Вибір мови з пошуком; `extra` додає перший пункт (наприклад «Авто»).
pub(crate) fn lang_combo_opt(ui: &mut egui::Ui, id: &str, value: &mut String, extra: Option<(&str, &str)>) {
    let shown = match extra {
        Some((v, l)) if value == v => l.to_string(),
        _ => crate::langs::label(value),
    };
    let fid = egui::Id::new((id, "filter"));
    egui::ComboBox::from_id_salt(id).width(190.0).height(460.0).selected_text(shown).show_ui(ui, |ui| {
        let mut f: String = ui.data_mut(|d| d.get_temp(fid).unwrap_or_default());
        ui.add(egui::TextEdit::singleline(&mut f).hint_text("…").desired_width(170.0));
        ui.data_mut(|d| d.insert_temp(fid, f.clone()));
        let f = f.to_lowercase();
        if let Some((v, l)) = extra {
            if f.is_empty() { ui.selectable_value(value, v.to_string(), l); }
        }
        for l in crate::langs::ALL {
            if !f.is_empty() && !l.0.to_lowercase().contains(&f) && !l.1.to_lowercase().contains(&f) && !l.2.to_lowercase().contains(&f) {
                continue;
            }
            ui.selectable_value(value, l.0.to_string(), crate::langs::label(l.0));
        }
    });
}

/// Скільки останніх рядків показувати в транскрипті (решта у файлах діалогу).
const TRANSCRIPT_TAIL: usize = 300;

#[derive(Clone, Copy, PartialEq)]
enum Page { Connection, Audio, Subtitles, Session, Dialogue, Transcribe, Duplex, Speak, Log }

impl Page {
    fn all() -> [(Page, Icon, &'static str); 9] {
        [(Page::Connection, Icon::Key, "nav.connection"), (Page::Audio, Icon::Mic, "nav.audio"),
         (Page::Subtitles, Icon::Subtitles, "nav.subtitles"), (Page::Session, Icon::Clock, "nav.sessions"),
         (Page::Dialogue, Icon::Document, "nav.dialogue"), (Page::Transcribe, Icon::Tone, "nav.transcribe"),
         (Page::Duplex, Icon::Duplex, "nav.duplex"), (Page::Speak, Icon::Keyboard, "nav.speak"), (Page::Log, Icon::List, "nav.log")]
    }
}

pub struct App {
    sh: Arc<Shared>,
    fonts: Arc<Vec<String>>,
    insp: Option<Page>,
    gemini_key: String,
    vertex_key: String,
    show_key: bool,
    inputs: Vec<String>,
    outputs: Vec<String>,
    applied_theme: Option<bool>,
    /// Кеш зібраної інструкції: (ключ вхідних даних, текст, підсумок); файл не читається на кожному кадрі.
    instr_cache: Option<(u64, String, crate::config::InstructionInfo)>,
    instr_preview: bool,
    instr_preview_rev: bool,
    trn_job: crate::transcribe::Job,
    tool_msg: Arc<std::sync::Mutex<String>>,
    tool_busy: Arc<std::sync::atomic::AtomicBool>,
    /// ffmpeg, yt-dlp і розмір моделі HT-Demucs (кешується до наступної дії з компонентами)
    tool_versions: Option<(Option<String>, Option<String>, u64)>,
    /// перелік моделей Whisper з Hugging Face (None, поки не перевіряли)
    wh_catalog: Arc<std::sync::Mutex<Option<Result<Vec<crate::whisper::Model>, String>>>>,
    /// скасування довгого завантаження (модель, встановлювач)
    dl_cancel: Arc<std::sync::atomic::AtomicBool>,
    purge_confirm: bool,
    upd: Arc<std::sync::Mutex<Option<Result<Option<crate::update::Release>, String>>>>,
    gloss_from_text: bool,
    mqtt_password: String,
    mqtt2_password: String,
    gloss_result: Arc<std::sync::Mutex<Option<String>>>,
    /// результат кнопки «Перевірити приглушення»
    duck_test: Arc<std::sync::Mutex<Option<String>>>,
    /// результат перевірки ключа API
    key_check: Arc<std::sync::Mutex<Option<String>>>,
    /// перелік моделей і голосів локальних серверів
    local_probe: Arc<std::sync::Mutex<Option<String>>>,
    /// перезапуск з етапу, щойно поточне завдання зупиниться
    trn_pending_restart: Option<String>,
    /// відкрите вікно журналу етапу
    trn_log_step: Option<String>,
    /// останній стан «ключ лише на сеанс», щоб переносити ключ між пам'яттю й сховищем
    key_session_prev: bool,
    /// розмова Gemini Live Duplex
    dx: duplex_page::DxShared,
    dx_session: Option<crate::duplex::Session>,
}

/// Піктограма вікна й панелі задач: білий квадрат із чорним знаком «еквалайзер» і тонкою сірою рамкою,
/// щоб знак не зливався ні з темним, ні зі світлим тлом (так само як assets/icon.svg і assets/strila.ico).
pub fn app_icon() -> egui::IconData {
    let n = 64usize;
    let mut rgba = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            // 4×4 надвибірка для згладжування
            let mut cov = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    // знак займає 72 % плитки з відступом 14 %
                    let fx = ((x as f32 + (sx as f32 + 0.5) / 4.0) * 100.0 / n as f32 - 14.0) / 0.72;
                    let fy = ((y as f32 + (sy as f32 + 0.5) / 4.0) * 100.0 / n as f32 - 14.0) / 0.72;
                    if widgets::logo_contains(fx, fy) {
                        cov += 1;
                    }
                }
            }
            let edge = x == 0 || y == 0 || x == n - 1 || y == n - 1;
            let bg = if edge { 0xC8u32 } else { 0xFF };
            let v = (bg * (16 - cov) / 16) as u8;
            let i = (y * n + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}

fn level_col(p: &Pal, l: Level) -> Color32 {
    match l { Level::Ok => p.ok, Level::Warn => p.warn, Level::Error => p.err, Level::Info => p.text2 }
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, sh: Arc<Shared>) -> Self {
        let fonts = Arc::new(fonts::install(&cc.egui_ctx).names);
        let _ = sh.ctx.set(cc.egui_ctx.clone());
        *sh.ctrl.repaint.lock().unwrap() = Some(cc.egui_ctx.clone());
        let gemini_key = sh.secrets.get(GEMINI_KEY);
        let mqtt_password = sh.secrets.get(crate::mqtt::PASSWORD_SECRET);
        let mqtt2_password = sh.secrets.get(crate::mqtt::PASSWORD_SECRET2);
        let vertex_key = sh.secrets.get(VERTEX_KEY);
        let need_setup = gemini_key.is_empty() && vertex_key.is_empty() && sh.settings.lock().unwrap().backend == BACKEND_GEMINI_KEY;
        let mut app = Self {
            sh, fonts, insp: if need_setup { Some(Page::Connection) } else { None },
            gemini_key, vertex_key, show_key: false, inputs: vec![], outputs: vec![], applied_theme: None, instr_cache: None, instr_preview: false, instr_preview_rev: false,
            trn_job: Default::default(), tool_msg: Default::default(), tool_busy: Default::default(), tool_versions: None,
            wh_catalog: Default::default(), dl_cancel: Default::default(), purge_confirm: false, upd: Default::default(),
            gloss_from_text: false, gloss_result: Default::default(), duck_test: Default::default(),
            mqtt_password, mqtt2_password, key_check: Default::default(), local_probe: Default::default(), key_session_prev: false, trn_pending_restart: None, trn_log_step: None,
            dx: Default::default(), dx_session: None,
        };
        app.key_session_prev = app.sh.settings.lock().unwrap().key_session_only;
        if app.sh.settings.lock().unwrap().models_auto_refresh && std::env::var("STRILA_DEMO").is_err() {
            crate::catalog::refresh_if_stale(app.sh.secrets.get(GEMINI_KEY));
        }
        app.refresh_devices();
        app.demo_from_env();
        {
            let mut s = app.sh.settings.lock().unwrap();
            if !app.fonts.iter().any(|f| *f == s.overlay_font) {
                s.overlay_font = app.fonts.first().cloned().unwrap_or_default();
            }
        }
        app
    }

    /// Для знімків екрана: STRILA_DEMO=1, STRILA_PAGE=connection|audio|subtitles|session|dialogue|log
    fn demo_from_env(&mut self) {
        if let Ok(p) = std::env::var("STRILA_PAGE") {
            self.insp = match p.as_str() {
                "connection" => Some(Page::Connection), "audio" => Some(Page::Audio), "subtitles" => Some(Page::Subtitles),
                "session" => Some(Page::Session), "dialogue" => Some(Page::Dialogue), "transcribe" => Some(Page::Transcribe), "duplex" => Some(Page::Duplex), "speak" => Some(Page::Speak),
                "log" => Some(Page::Log), _ => None,
            };
        }
        if std::env::var("STRILA_DEMO").is_err() {
            return;
        }
        if let Ok(mode) = std::env::var("STRILA_DEMO_WF") {
            let run = mode == "run";
            // знімок воркфлоу перекладу відео під час паузи для перевірки глосарія
            let settings = self.sh.settings.lock().unwrap().clone();
            if let Ok(spec) = self.trn_spec(&settings) {
                use crate::vtx::StepState;
                let mut steps = crate::vtx::plan(&spec);
                for st in steps.iter_mut() {
                    (st.state, st.note) = match st.id {
                        "download" => (StepState::Done, "182 MB".into()),
                        "asr" => (StepState::Done, crate::i18n::tf("wf.segments", &[&214, &"18:42"])),
                        "glossary" => (StepState::Done, crate::i18n::tf("wf.terms", &[&63])),
                        "review" => (if run { StepState::Done } else { StepState::Waiting }, String::new()),
                        "cost" if run => (StepState::Done, "≈ USD 1.68".into()),
                        "proofread" if run => (StepState::Done, String::new()),
                        "translate" if run => (StepState::Running, String::new()),
                        _ => (StepState::Pending, String::new()),
                    };
                }
                if run {
                    if let Some(st) = steps.iter_mut().find(|s| s.id == "translate") { st.progress = 0.4; }
                }
                let mut g = self.trn_job.state.lock().unwrap();
                g.steps = steps;
                g.progress = if run { 0.87 } else { 0.72 };
                if run {
                    g.stage = crate::i18n::tf("trn.st_translate_n", &[&"EN", &"UK", &4, &10]);
                } else {
                    g.stage = t("wf.st_review").into();
                    g.waiting = Some("review".into());
                    g.waiting_file = Some(std::path::PathBuf::from("glossary_en-uk.txt"));
                }
            }
        }
        if std::env::var("STRILA_STRESS").is_ok() {
            // імітація потоку подій живої сесії (для пошуку проблем із вікнами)
            let sh = self.sh.clone();
            std::thread::spawn(move || {
                let mut k = 0u64;
                loop {
                    k += 1;
                    if let Some(c) = sh.ctrl.repaint.lock().unwrap().clone() { c.request_repaint_of(egui::ViewportId::ROOT); }
                    {
                        let mut l = sh.live.lock().unwrap();
                        l.ov_partial = [format!("partial {k}"), format!("частково {k}")];
                        l.ov_last_update = std::time::Instant::now();
                    }
                    sh.status(format!("stress {k}"), Level::Info);
                    if std::env::var("STRILA_STRESS").as_deref() == Ok("ghost") && k % 100 == 0 {
                        // навмисно створює «чуже» вікно, щоб перевірити захист
                        if let Some(c) = sh.ctx.get() { c.request_repaint_of(egui::ViewportId::from_hash_of("ghost-test")); }
                    }
                    if std::env::var("STRILA_STRESS").as_deref() == Ok("toggle") && k % 150 == 0 {
                        let mut g = sh.settings.lock().unwrap();
                        g.floating_enabled = !g.floating_enabled;
                    }
                    std::thread::sleep(Duration::from_millis(3));
                }
            });
        }
        let mut l = self.sh.live.lock().unwrap();
        l.add_event_line("EN → UK · 10:02:11".into(), false);
        let pairs = [("Good morning, colleagues, and welcome to the planning workshop on the new tram line.",
                      "Доброго ранку, колеги, і ласкаво просимо на робочу зустріч щодо планування нової трамвайної лінії."),
                     ("Today we will compare three route options and agree on the timeline for public consultations.",
                      "Сьогодні ми порівняємо три варіанти маршруту й погодимо графік громадських обговорень."),
                     ("Residents will be able to comment on each option online.",
                      "Мешканці зможуть коментувати кожен варіант онлайн.")];
        for (i, (en, uk)) in pairs.iter().enumerate() {
            let time = format!("10:02:{:02}", 14 + i * 7);
            l.lines[0].push_back(state::Line { time: time.clone(), lang: "en".into(), text: en.to_string(), reverse: false, event: false });
            l.lines[1].push_back(state::Line { time, lang: "uk".into(), text: uk.to_string(), reverse: false, event: false });
            l.ov_lines[0].push_back(en.to_string());
            l.ov_lines[1].push_back(uk.to_string());
        }
        l.partial = ["The first public hearing".into(), "Перші громадські слухання".into()];
        l.ov_partial = l.partial.clone();
        l.metrics = Some(crate::controller::Metrics { elapsed: 1834.0, conn_age: 412.0, conn_label: "#3".into(), reconnects: 2,
                                                      in_backlog: 0.2, out_backlog: 0.8, cost: 1.12 });
        l.running = true;
        l.levels = (-17.0, -9.0);
        l.status = (tf("st.connected", &[&3, &"gemini-4-live-translate, compression"]), Level::Ok);
        if std::env::var("STRILA_DEMO_SPEAK").is_ok() {
            // знімок віджета «Озвучити»: блок, що звучить, з обвідною
            let pcm: Vec<i16> = (0..24000 * 6).map(|i| {
                let t = i as f32 / 24000.0;
                ((t * 9.0).sin().abs() * 9000.0 * (t * 220.0 * 6.28).sin()) as i16
            }).collect();
            let env = std::sync::Arc::new(crate::speak::envelope(&pcm, 24000));
            let text = "Перепрошую, у мене зараз проблеми з мікрофоном, тому відповідаю текстом.".to_string();
            self.sh.speaker.blocks.lock().unwrap().push(crate::speak::Block {
                id: 9001, text: text.clone(), spoken: text, state: crate::speak::State::Playing,
                play_at: Some(std::time::Instant::now() + std::time::Duration::from_secs(10)), dur_s: 30.0, env,
                pcm: None, listen_only: false });
            let mut g = self.sh.settings.lock().unwrap();
            g.spk_floating = true;
        }
    }

    fn refresh_devices(&mut self) {
        self.inputs = audio::list_input_devices();
        self.outputs = audio::list_output_devices();
        let cables: Vec<&String> = self.inputs.iter().filter(|d| d.to_lowercase().contains("cable") || d.to_lowercase().contains("voicemeeter")).collect();
        self.sh.live.lock().unwrap().log(format!("Devices: in {}, out {}{}", self.inputs.len(), self.outputs.len(),
            if cables.is_empty() { String::new() } else { format!("; virtual cables: {}", cables.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")) }));
    }

    fn apply_theme(&mut self, ctx: &egui::Context, p: &Pal) {
        if self.applied_theme == Some(p.dark) {
            return;
        }
        self.applied_theme = Some(p.dark);
        let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = p.panel;
        v.window_fill = p.panel;
        v.extreme_bg_color = p.surface;
        v.faint_bg_color = p.raised;
        v.code_bg_color = p.raised;
        v.window_stroke = Stroke::new(1.0_f32, p.border);
        v.window_corner_radius = egui::CornerRadius::ZERO;
        v.menu_corner_radius = egui::CornerRadius::ZERO;
        v.window_shadow = egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(70) };
        v.popup_shadow = egui::Shadow { offset: [0, 3], blur: 8, spread: 0, color: Color32::from_black_alpha(60) };
        let set = |w: &mut egui::style::WidgetVisuals, bg: Color32, stroke: Stroke, fg: Stroke| {
            w.bg_fill = bg;
            w.weak_bg_fill = bg;
            w.bg_stroke = stroke;
            w.fg_stroke = fg;
            w.corner_radius = egui::CornerRadius::ZERO;
            w.expansion = 0.0;
        };
        set(&mut v.widgets.noninteractive, p.panel, Stroke::new(1.0_f32, p.divider), Stroke::new(1.0_f32, p.text2));
        set(&mut v.widgets.inactive, p.raised, Stroke::new(1.0_f32, p.border), Stroke::new(1.0_f32, p.text));
        set(&mut v.widgets.hovered, p.hover, Stroke::new(1.0_f32, p.text3), Stroke::new(1.0_f32, p.text));
        set(&mut v.widgets.active, p.pressed, Stroke::new(1.0_f32, p.accent), Stroke::new(1.0_f32, p.text));
        set(&mut v.widgets.open, p.pressed, Stroke::new(1.0_f32, p.accent), Stroke::new(1.0_f32, p.text));
        v.selection.bg_fill = if p.dark { p.accent_dim } else { p.accent_dim };
        v.selection.stroke = Stroke::new(1.0_f32, if p.dark { Color32::WHITE } else { p.accent });
        v.hyperlink_color = p.accent;
        v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.55 };
        v.slider_trailing_fill = true;
        v.text_cursor.stroke = Stroke::new(2.0_f32, p.accent);
        v.striped = false;
        ctx.set_visuals(v);
        ctx.style_mut(|st| {
            st.spacing.item_spacing = Vec2::new(8.0, 6.0);
            st.spacing.button_padding = Vec2::new(10.0, 4.0);
            st.spacing.interact_size = Vec2::new(40.0, 26.0);
            st.spacing.slider_width = 190.0;
            st.spacing.combo_width = 260.0;
            st.spacing.scroll = egui::style::ScrollStyle::thin();
            st.spacing.menu_margin = Margin::same(4);
            st.text_styles.insert(egui::TextStyle::Body, ui_font(13.5));
            st.text_styles.insert(egui::TextStyle::Button, ui_font(13.0));
            st.text_styles.insert(egui::TextStyle::Small, ui_font(11.5));
            st.text_styles.insert(egui::TextStyle::Monospace, mono(12.5));
            st.text_styles.insert(egui::TextStyle::Heading, semibold(15.0));
        });
    }

    fn save(&mut self) {
        let session = self.sh.settings.lock().unwrap().key_session_only;
        let mode_changed = session != self.key_session_prev;
        self.key_session_prev = session;
        for (name, value) in [(GEMINI_KEY, self.gemini_key.clone()), (VERTEX_KEY, self.vertex_key.clone())] {
            if mode_changed || value.trim() != self.sh.secrets.get(name) {
                if session { self.sh.secrets.set_session(name, &value) } else { self.sh.secrets.set(name, &value) }
            }
        }
        self.sh.save_settings();
    }

    fn hotkeys(&mut self, ctx: &egui::Context) {
        let (f7, f8, f9, f10, f11, ctrl_l, ctrl_s) = ctx.input(|i| (i.key_pressed(egui::Key::F7), i.key_pressed(egui::Key::F8), i.key_pressed(egui::Key::F9),
            i.key_pressed(egui::Key::F10), i.key_pressed(egui::Key::F11), i.modifiers.command && i.key_pressed(egui::Key::L),
            i.modifiers.command && i.key_pressed(egui::Key::S)));
        if ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::R)) {
            self.save();
            self.sh.toggle_meeting();
        }
        // Ctrl+Shift+T: «Написати й озвучити»
        if ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::T)) {
            self.insp = Some(Page::Speak);
        }
        // Ctrl+Shift+Y: плаваючий віджет «Озвучити»
        if ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::Y)) {
            let mut g = self.sh.settings.lock().unwrap();
            g.spk_floating = !g.spk_floating;
        }
        if ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::C)) {
            self.save();
            self.sh.toggle_captions();
        }
        if f7 { self.sh.toggle_mic_reply(); }
        if f8 { self.sh.toggle_direction(); }
        if f9 { self.save(); self.sh.toggle_run(); }
        if f10 { self.sh.toggle_pause(); }
        if f11 { self.sh.toggle_voice(); }
        if ctrl_l {
            let mut s = self.sh.settings.lock().unwrap();
            s.overlay_enabled = !s.overlay_enabled;
        }
        if ctrl_s {
            self.save();
            self.sh.status(t("saved").into(), Level::Ok);
        }
    }

    // ================================================================ тулбар
    fn toolbar(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let running = self.sh.is_running();
        let (s, e) = {
            let s = self.sh.settings.lock().unwrap();
            (s.clone(), s.effective())
        };
        let (metrics, levels, live_running) = {
            let l = self.sh.live.lock().unwrap();
            (l.metrics.clone(), l.levels, l.running)
        };
        let paused = self.sh.ctrl.paused.load(std::sync::atomic::Ordering::Relaxed);
        let running = running || live_running;
        // у вузькому вікні перемикачі лишаються самими значками (назва в підказці), щоб нічого не накладалось
        let compact = ui.available_width() < 1320.0;
        let lbl = |s: &'static str| if compact { "" } else { s };
        let tip = |name: &str, extra: &str| if compact { format!("{name} · {extra}") } else { extra.to_string() };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // логотип
            let (r, _) = ui.allocate_exact_size(Vec2::new(20.0, 20.0), Sense::hover());
            paint_logo(ui.painter(), r, if p.dark { p.text } else { Color32::BLACK });
            ui.label(RichText::new(APP_NAME).font(semibold(16.0)).color(p.text)).on_hover_text(APP_FULL_NAME);
            ui.label(RichText::new(version_label()).font(ui_font(11.0)).color(p.text3))
                .on_hover_text(format!("{APP_VERSION} · build {}", build_id()));
            vsep(ui, p, 28.0);
            // старт/стоп
            let (icon, label, variant) = if running { (Icon::Stop, t("btn.stop"), 2) } else { (Icon::Play, t("btn.start"), 1) };
            if button(ui, p, Some(icon), label, variant, 104.0, 32.0).on_hover_text("F9").clicked() {
                self.save();
                self.sh.toggle_run();
            }
            ui.add_space(4.0);
            // напрямок
            let (fwd, rev) = if s.is_reverse() {
                (format!("{} → {}", e.target_lang.to_uppercase(), e.source_lang.to_uppercase()),
                 format!("{} → {}", e.source_lang.to_uppercase(), e.target_lang.to_uppercase()))
            } else {
                (format!("{} → {}", e.source_lang.to_uppercase(), e.target_lang.to_uppercase()),
                 format!("{} → {}", e.target_lang.to_uppercase(), e.source_lang.to_uppercase()))
            };
            if s.parallel_reverse {
                // обидва напрямки: кнопка міняє мови місцями (співрозмовник ⇄ я) і перезапускає пару сесій
                let both = format!("{} ⇄ {}", s.source_lang.to_uppercase(), s.target_lang.to_uppercase());
                let tip = format!("{} · F8", tf("dir.both_tip", &[&s.source_lang.to_uppercase(), &s.target_lang.to_uppercase()]));
                if button(ui, p, Some(Icon::Swap), &both, 1, 110.0, 32.0).on_hover_text(tip).clicked() {
                    self.sh.toggle_direction();
                }
            } else {
                let mut d = s.direction.clone();
                let r = ui.scope(|ui| segmented(ui, p, &mut d, &[("forward", fwd), ("reverse", rev)], Some(&[p.accent, p.reverse])));
                if r.inner {
                    self.sh.toggle_direction();
                }
                r.response.on_hover_text(format!("{} · F8", t("aud.reverse")));
            }
            // моя відповідь: паралельна сесія з мікрофона, вмикається й посеред розмови
            let mic_on = s.parallel_reverse;
            let mic_tip = format!("{} · F7", tf("tog.mic_tip", &[&e.target_lang.to_uppercase(), &e.source_lang.to_uppercase()]));
            if toggle(ui, p, if mic_on { Icon::Mic } else { Icon::MicOff }, lbl(t("tog.mic")), mic_on, &tip(t("tog.mic"), &mic_tip)).clicked() {
                self.sh.toggle_mic_reply();
            }
            vsep(ui, p, 28.0);
            if toggle(ui, p, Icon::Pause, lbl(t("tog.pause")), paused, &tip(t("tog.pause"), "F10")).clicked() { self.sh.toggle_pause(); }
            if toggle(ui, p, if s.voice_enabled { Icon::Speaker } else { Icon::Mute }, lbl(t("tog.voice")), s.voice_enabled, &tip(t("tog.voice"), "F11")).clicked() {
                self.sh.toggle_voice();
            }
            if toggle(ui, p, Icon::Subtitles, lbl(t("tog.subtitles")), s.overlay_enabled, &tip(t("tog.subtitles"), "Ctrl+L")).clicked() {
                let mut g = self.sh.settings.lock().unwrap();
                g.overlay_enabled = !g.overlay_enabled;
            }
            if toggle(ui, p, Icon::Panel, lbl(t("tog.panel")), s.floating_enabled, &tip(t("tog.panel"), t("sub.panel_show"))).clicked() {
                let mut g = self.sh.settings.lock().unwrap();
                g.floating_enabled = !g.floating_enabled;
            }
            // мікшер: усі гучності в одному місці, діють одразу
            let mix_id = ui.make_persistent_id("mixer");
            let open = ui.memory(|m| m.is_popup_open(mix_id));
            let r = toggle(ui, p, Icon::Tone, lbl(t("tog.mixer")), open, &tip(t("tog.mixer"), t("mix.tip")));
            if r.clicked() {
                ui.memory_mut(|m| m.toggle_popup(mix_id));
            }
            egui::popup_below_widget(ui, mix_id, &r, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                ui.set_min_width(380.0);
                self.mixer(ui, p);
            });
            // запис наради без перекладу
            let meet = self.sh.meeting_info();
            let mlabel = match meet {
                Some((secs, _)) => format!("● {}", fmt_hms(secs)),
                None => lbl(t("tog.meeting")).to_string(),
            };
            if toggle(ui, p, Icon::Document, &mlabel, meet.is_some(), &tip(t("tog.meeting"), &format!("{} · Ctrl+Shift+R", t("meet.tip")))).clicked() {
                self.save();
                self.sh.toggle_meeting();
            }
            if meet.is_some() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            }
            // лише субтитри: розпізнавання без перекладу, показ і трансляція
            let cap = self.sh.captions_on();
            if toggle(ui, p, Icon::Subtitles, lbl(t("tog.captions")), cap, &tip(t("tog.captions"), &format!("{} · Ctrl+Shift+C", t("cap.tip")))).clicked() {
                self.save();
                self.sh.toggle_captions();
            }
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                // справа наліво; що не вміщується, не малюється (спершу зникають індикатори рівня)
                let fits = |ui: &egui::Ui, w: f32| ui.available_width() >= w + 10.0;
                let cost = self.sh.dialogue_cost();
                readout(ui, p, t("m.dialogue_cost"), &format!("USD {cost:.3}"), p.text, 96.0)
                    .on_hover_text(t("m.dialogue_cost_hint"));
                // субтитри без перекладу: свій час і вартість; інакше додаткові витрати поза сесією перекладу
                if self.sh.captions_on() {
                    let (d, c) = self.sh.captions_meter();
                    readout(ui, p, t("m.cap_cost"), &format!("USD {c:.3}"), p.text, 96.0).on_hover_text(t("m.cap_cost_hint"));
                    readout(ui, p, t("m.cap_time"), &fmt_hms(d), p.text, 76.0);
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                } else if crate::costs::total() > 0.0005 {
                    readout(ui, p, t("m.extra_cost"), &format!("USD {:.3}", crate::costs::total()), p.text2, 96.0)
                        .on_hover_text(t("m.extra_cost_hint"));
                }
                let tv = self.sh.timer.lock().unwrap().clone();
                let now = chrono::Local::now().naive_local();
                if !fits(ui, 76.0) { return; }
                if let Some(d) = tv.stop_at.filter(|_| live_running) {
                    let left = (d - now).num_seconds();
                    readout(ui, p, t("m.timer"), &crate::schedule::fmt_left(left),
                            if left <= crate::schedule::STOP_WARN_S { p.warn } else { p.text }, 64.0)
                        .on_hover_text(tf("tmr.stop_at", &[&d.format("%H:%M"), &crate::schedule::fmt_left(left)]));
                } else if let Some(d) = tv.next_start.filter(|_| !live_running) {
                    readout(ui, p, t("m.timer"), &format!("▶ {}", d.format("%H:%M")), p.text2, 64.0)
                        .on_hover_text(tf("tmr.next_start", &[&d.format("%d.%m.%Y %H:%M")]));
                }
                let (rot, warn) = match &metrics {
                    Some(m) if live_running && m.conn_age > 0.0 => {
                        let (t_, w) = rotation_text(&s, m.conn_age);
                        (t_.trim_start_matches("⟳ ").to_string(), w)
                    }
                    _ => ("--:--".into(), false),
                };
                if !fits(ui, 72.0) { return; }
                readout(ui, p, t("m.rotation"), &rot, if warn { p.warn } else { p.text }, 72.0)
                    .on_hover_text(t("m.rotation_hint"));
                if !fits(ui, 76.0) { return; }
                let tc = metrics.as_ref().filter(|_| live_running).map(|m| fmt_hms(m.elapsed)).unwrap_or_else(|| "0:00:00".into());
                readout(ui, p, t("m.session"), &tc, if live_running { p.text } else { p.text3 }, 76.0);
                if !fits(ui, 190.0) { return; }
                vsep(ui, p, 28.0);
                let (a, b) = if live_running { levels } else { (-90.0, -90.0) };
                meter_pair(ui, p, [t("m.input"), t("m.output")], [a, b], 170.0);
            });
        });
    }

    // ================================================================ рядок стану
    fn status_bar(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let ((msg, lvl), metrics, running) = {
            let l = self.sh.live.lock().unwrap();
            (l.status.clone(), l.metrics.clone(), l.running)
        };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            led(ui, if running { p.ok } else { level_col(p, lvl) }, 7.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, p, Icon::Contrast, 22.0, false, t("theme.dark")).clicked() {
                    let mut g = self.sh.settings.lock().unwrap();
                    g.dark_theme = !g.dark_theme;
                }
                for (code, lbl) in [("en", "EN"), ("uk", "UA")] {
                    let on = i18n::lang() == i18n::lang_from_code(code);
                    let r = ui.add(egui::Label::new(RichText::new(lbl).font(semibold(10.5)).color(if on { p.text } else { p.text3 }))
                        .sense(Sense::click())).on_hover_text(t("ui.lang"));
                    if r.clicked() {
                        set_lang(i18n::lang_from_code(code));
                        self.sh.settings.lock().unwrap().ui_lang = code.into();
                    }
                    ui.add_space(4.0);
                }
                vsep(ui, p, 14.0);
                ui.add_space(4.0);
                let item = |ui: &mut egui::Ui, label: &str, value: String| {
                    ui.label(RichText::new(value).font(mono(11.5)).color(p.text2));
                    ui.label(RichText::new(label).font(ui_font(11.5)).color(p.text3));
                };
                if let Some(m) = metrics.filter(|_| running) {
                    item(ui, t("m.session_cost"), format!("USD {:.3}", m.cost));
                    vsep(ui, p, 14.0);
                    item(ui, t("m.voice_queue"), format!("{:.1} s", m.out_backlog));
                    vsep(ui, p, 14.0);
                    item(ui, t("m.in_buffer"), format!("{:.1} s", m.in_backlog));
                    vsep(ui, p, 14.0);
                    item(ui, t("m.reconnects"), m.reconnects.to_string());
                    vsep(ui, p, 14.0);
                    item(ui, t("m.connection"), m.conn_label.clone());
                    vsep(ui, p, 14.0);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(msg).font(ui_font(12.0)).color(level_col(p, lvl))).truncate());
                });
            });
        });
    }

    // ================================================================ рейка інспектора
    fn rail(&mut self, ui: &mut egui::Ui, p: &Pal) {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (page, icon, key) in Page::all() {
            let active = self.insp == Some(page);
            let r = icon_button(ui, p, icon, 44.0, active, t(key));
            if active {
                ui.painter().rect_filled(Rect::from_min_size(r.rect.left_top(), Vec2::new(2.0, r.rect.height())), 0.0, p.accent);
            }
            if r.clicked() {
                self.insp = if active { None } else { Some(page) };
            }
        }
    }

    // ================================================================ транскрипт
    fn transcript(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let (lines, partial, running) = {
            let l = self.sh.live.lock().unwrap();
            // показуємо лише останні рядки: повний текст зберігається у файлах діалогу
            let tail = |q: &std::collections::VecDeque<state::Line>| -> Vec<state::Line> {
                q.iter().skip(q.len().saturating_sub(TRANSCRIPT_TAIL)).cloned().collect()
            };
            ([tail(&l.lines[0]), tail(&l.lines[1])], l.partial.clone(), l.running || (l.meeting_view && l.meeting_live))
        };
        let meeting_view = self.sh.live.lock().unwrap().meeting_view;
        let e = self.sh.settings.lock().unwrap().effective();
        let rev = e.is_reverse();
        // шапка
        let full = ui.available_rect_before_wrap();
        let head = Rect::from_min_size(full.min, Vec2::new(full.width(), 38.0));
        ui.painter().rect_filled(head, 0.0, p.panel);
        ui.painter().line_segment([head.left_bottom(), head.right_bottom()], Stroke::new(1.0_f32, p.divider));
        ui.scope_builder(egui::UiBuilder::new().max_rect(head.shrink2(Vec2::new(14.0, 0.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(caps(t("tr.title"), p));
                ui.add_space(8.0);
                let (folder, sessions, n) = {
                    let d = self.sh.dialogue.lock().unwrap();
                    (d.folder.clone(), d.sessions, d.translated_lines())
                };
                let info = match &folder {
                    Some(f) => tf("dlg.info", &[&f.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default(), &sessions, &n]),
                    None => t("dlg.not_started").into(),
                };
                // місце для п'яти кнопок праворуч, щоб довгий текст не заходив під них
                let w = (ui.available_width() - 5.0 * 32.0 - 12.0).max(40.0);
                ui.scope(|ui| {
                    ui.set_max_width(w);
                    ui.add(egui::Label::new(RichText::new(info.clone()).font(ui_font(11.5)).color(p.text3)).truncate())
                        .on_hover_text(info);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if icon_button(ui, p, Icon::Close, 30.0, false, t("dlg.clear")).clicked() { self.sh.live.lock().unwrap().clear_text(); }
                    if icon_button(ui, p, Icon::Folder, 30.0, false, t("dlg.folder")).clicked() {
                        let path = folder.clone().unwrap_or_else(|| e.output_dir.clone().into());
                        let _ = std::fs::create_dir_all(&path);
                        let _ = open::that(path);
                    }
                    if icon_button(ui, p, Icon::External, 30.0, false, t("dlg.open_html")).clicked() { self.open_html(); }
                    if icon_button(ui, p, Icon::Export, 30.0, false, t("dlg.save_as")).clicked() { self.save_dialogue_as(); }
                    if icon_button(ui, p, Icon::Plus, 30.0, false, t("dlg.new")).clicked() { self.new_dialogue(); }
                });
            });
        });
        // дві панелі
        let body = Rect::from_min_max(Pos2::new(full.left(), head.bottom() + 1.0), full.max);
        let mid = body.center().x.round();
        let panes = [Rect::from_min_max(body.min, Pos2::new(mid, body.bottom())),
                     Rect::from_min_max(Pos2::new(mid + 1.0, body.top()), body.max)];
        ui.painter().rect_filled(body, 0.0, p.surface);
        ui.painter().line_segment([Pos2::new(mid + 0.5, body.top()), Pos2::new(mid + 0.5, body.bottom())], Stroke::new(1.0_f32, p.divider));
        for i in 0..2 {
            let r = panes[i];
            let ph = Rect::from_min_size(r.min, Vec2::new(r.width(), 30.0));
            ui.painter().line_segment([ph.left_bottom(), ph.right_bottom()], Stroke::new(1.0_f32, p.divider));
            let lang = if i == 0 { &e.source_lang } else { &e.target_lang };
            ui.scope_builder(egui::UiBuilder::new().max_rect(ph.shrink2(Vec2::new(14.0, 0.0))), |ui| {
                ui.horizontal_centered(|ui| {
                    if meeting_view {
                        ui.label(caps(if i == 0 { t("meet.others") } else { t("meet.me") }, p));
                    } else {
                        ui.label(caps(if i == 0 { t("col.original") } else { t("col.translation") }, p));
                        ui.label(RichText::new(lang.to_uppercase()).font(semibold(10.5)).color(p.dir(rev)));
                    }
                    if running && !partial[i].is_empty() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(t("tr.live")).font(semibold(9.5)).color(p.err).extra_letter_spacing(0.8));
                            led(ui, p.err, 6.0);
                        });
                    }
                });
            });
            let content = Rect::from_min_max(Pos2::new(r.left(), ph.bottom() + 1.0), r.max);
            ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                egui::ScrollArea::vertical().id_salt(("pane", i)).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    ui.add_space(10.0);
                    let text_size = if i == 1 { 15.5 } else { 14.5 };
                    if lines[i].is_empty() && partial[i].is_empty() {
                        ui.add_space(content.height() * 0.35);
                        ui.vertical_centered(|ui| { ui.label(RichText::new(t("tr.empty")).font(ui_font(12.5)).color(p.text3)); });
                    }
                    for l in &lines[i] {
                        if l.event {
                            let (rr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
                            let painter = ui.painter();
                            let g = painter.layout_no_wrap(l.text.to_uppercase(), semibold(9.5), p.text3);
                            let tw = g.size().x + 16.0;
                            let y = rr.center().y;
                            painter.line_segment([Pos2::new(rr.left() + 14.0, y), Pos2::new(rr.center().x - tw / 2.0, y)], Stroke::new(1.0_f32, p.divider));
                            painter.line_segment([Pos2::new(rr.center().x + tw / 2.0, y), Pos2::new(rr.right() - 14.0, y)], Stroke::new(1.0_f32, p.divider));
                            painter.galley(Pos2::new(rr.center().x - g.size().x / 2.0, y - g.size().y / 2.0), g, p.text3);
                            continue;
                        }
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(14.0);
                            let (tr, _) = ui.allocate_exact_size(Vec2::new(62.0, 20.0), Sense::hover());
                            ui.painter().text(Pos2::new(tr.left(), tr.top() + 3.0), Align2::LEFT_TOP, &l.time, mono(11.0), p.text3);
                            let (lr, _) = ui.allocate_exact_size(Vec2::new(28.0, 20.0), Sense::hover());
                            ui.painter().text(Pos2::new(lr.left(), lr.top() + 3.0), Align2::LEFT_TOP, l.lang.to_uppercase(), semibold(10.0), p.dir(l.reverse));
                            let w = ui.available_width() - 14.0;
                            ui.allocate_ui_with_layout(Vec2::new(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                                ui.set_width(w);
                                ui.add(egui::Label::new(RichText::new(&l.text).font(ui_font(text_size)).color(p.text)).wrap());
                            });
                        });
                        ui.add_space(8.0);
                    }
                    if !partial[i].is_empty() {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(14.0 + 62.0 + 28.0);
                            let blink = (ui.input(|i| i.time) * 2.0) as i64 % 2 == 0;
                            let w = ui.available_width() - 14.0;
                            ui.allocate_ui_with_layout(Vec2::new(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                                ui.set_width(w);
                                ui.add(egui::Label::new(RichText::new(format!("{}{}", partial[i], if blink { " ▍" } else { "  " }))
                                    .font(ui_font(text_size)).color(p.text3).italics()).wrap());
                            });
                        });
                    }
                    ui.add_space(14.0);
                });
            });
        }
        ui.allocate_rect(full, Sense::hover());
    }

    // ================================================================ інспектор
    fn inspector(&mut self, ui: &mut egui::Ui, p: &Pal, page: Page) {
        let title = Page::all().iter().find(|(pg, _, _)| *pg == page).map(|(_, _, k)| t(k)).unwrap_or("");
        let head = Rect::from_min_size(ui.max_rect().min, Vec2::new(ui.max_rect().width(), 38.0));
        ui.painter().line_segment([head.left_bottom(), head.right_bottom()], Stroke::new(1.0_f32, p.divider));
        ui.scope_builder(egui::UiBuilder::new().max_rect(head.shrink2(Vec2::new(14.0, 0.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new(title).font(semibold(13.5)).color(p.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, p, Icon::Close, 26.0, false, t("insp.close")).clicked() { self.insp = None; }
                });
            });
        });
        let body = Rect::from_min_max(Pos2::new(head.left(), head.bottom() + 1.0), ui.max_rect().max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            egui::ScrollArea::vertical().id_salt(("insp", page as u8)).auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin { left: 14, right: 14, top: 4, bottom: 18 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match page {
                        Page::Connection => self.page_connection(ui, p),
                        Page::Audio => self.page_audio(ui, p),
                        Page::Subtitles => self.page_subtitles(ui, p),
                        Page::Session => self.page_session(ui, p),
                        Page::Dialogue => self.page_dialogue(ui, p),
                        Page::Transcribe => self.page_transcribe(ui, p),
                        Page::Duplex => self.page_duplex(ui, p),
                        Page::Speak => self.page_speak(ui, p),
                        Page::Log => self.page_log(ui, p),
                    }
                });
            });
        });
        ui.allocate_rect(ui.max_rect(), Sense::hover());
    }

    fn device_combo(ui: &mut egui::Ui, id: &str, value: &mut String, devices: &[String], specials: &[(&str, &str)]) {
        let shown = specials.iter().find(|(c, _)| *c == value.as_str()).map(|(_, l)| t(l).to_string())
            .unwrap_or_else(|| if value.is_empty() { t("aud.default").to_string() } else { value.clone() });
        let w = (ui.available_width() - 4.0).max(160.0);
        egui::ComboBox::from_id_salt(id).width(w).selected_text(shown).truncate().show_ui(ui, |ui| {
            for (code, label) in specials {
                ui.selectable_value(value, code.to_string(), t(label));
            }
            if !devices.is_empty() {
                ui.separator();
            }
            for d in devices {
                ui.selectable_value(value, d.clone(), d);
            }
        });
    }

    fn colour(ui: &mut egui::Ui, hex: &mut String) {
        let mut c = parse_hex(hex);
        if ui.color_edit_button_srgb(&mut c).changed() {
            *hex = to_hex(c);
        }
        ui.label(RichText::new(hex.as_str()).font(mono(11.5)).color(ui.visuals().weak_text_color()));
    }

    // ---------------------------------------------------------------- підключення
    fn page_connection(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        if section_header(ui, p, "conn-method", t("conn.method"), true) {
            ui.add_space(4.0);
            for (code, key) in [(BACKEND_GEMINI_KEY, "conn.gemini_key"), (BACKEND_VERTEX_ADC, "conn.vertex_adc"),
                                (BACKEND_VERTEX_SA, "conn.vertex_sa"), (BACKEND_VERTEX_EXPRESS, "conn.vertex_express")] {
                let sel = s.backend == code;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                let painter = ui.painter();
                painter.rect_filled(r, 0.0, if sel { p.raised } else if resp.hovered() { p.hover.gamma_multiply(0.5) } else { Color32::TRANSPARENT });
                if sel {
                    painter.rect_filled(Rect::from_min_size(r.min, Vec2::new(2.0, r.height())), 0.0, p.accent);
                }
                painter.text(Pos2::new(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, t(key), ui_font(12.5), if sel { p.text } else { p.text2 });
                if resp.clicked() { s.backend = code.into(); }
            }
            ui.add_space(8.0);
        }
        if s.backend == BACKEND_GEMINI_KEY {
            if section_header(ui, p, "conn-key", t("conn.gemini_key"), true) {
                ui.add_space(6.0);
                let show = self.show_key;
                row(ui, p, t("conn.api_key"), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.gemini_key).password(!show).desired_width(ui.available_width() - 40.0).font(mono(12.5)));
                    if icon_button(ui, p, Icon::Contrast, 26.0, show, "show / hide").clicked() { self.show_key = !self.show_key; }
                });
                row(ui, p, "", |ui| {
                    if button(ui, p, Some(Icon::External), t("conn.get_key"), 0, 0.0, 26.0).clicked() { let _ = open::that("https://aistudio.google.com/apikey"); }
                });
                self.key_security(ui, p, &mut s);
                hint(ui, p, t("conn.billing_hint"));
                ui.add_space(8.0);
            }
        } else if section_header(ui, p, "conn-vertex", "Google Cloud Agent Platform", true) {
            ui.add_space(6.0);
            if s.backend != BACKEND_VERTEX_EXPRESS {
                row(ui, p, t("conn.project"), |ui| ui.add(egui::TextEdit::singleline(&mut s.vertex_project).hint_text(t("conn.project_hint")).desired_width(ui.available_width())));
                row(ui, p, t("conn.location"), |ui| ui.add(egui::TextEdit::singleline(&mut s.vertex_location).desired_width(120.0)));
                hint(ui, p, t("conn.location_hint"));
            }
            if s.backend == BACKEND_VERTEX_SA {
                row(ui, p, t("conn.sa_file"), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut s.vertex_sa_file).desired_width(ui.available_width() - 90.0));
                    if button(ui, p, None, t("btn.choose"), 0, 0.0, 26.0).clicked() {
                        if let Some(f) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                            s.vertex_sa_file = f.display().to_string();
                            if s.vertex_project.is_empty() {
                                if let Ok(Ok(v)) = std::fs::read_to_string(&f).map(|t| serde_json::from_str::<serde_json::Value>(&t)) {
                                    if let Some(pid) = v["project_id"].as_str() { s.vertex_project = pid.to_string(); }
                                }
                            }
                        }
                    }
                });
            }
            if s.backend == BACKEND_VERTEX_EXPRESS {
                let show = self.show_key;
                row(ui, p, t("conn.express_key"), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.vertex_key).password(!show).desired_width(ui.available_width() - 40.0).font(mono(12.5)));
                    if icon_button(ui, p, Icon::Contrast, 26.0, show, "show / hide").clicked() { self.show_key = !self.show_key; }
                });
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if s.backend == BACKEND_VERTEX_ADC {
                    if button(ui, p, Some(Icon::Key), t("conn.gcloud_login"), 1, 0.0, 28.0).clicked() { gcloud_login(&self.sh, &s.vertex_project); }
                    if button(ui, p, Some(Icon::External), t("conn.install_gcloud"), 0, 0.0, 28.0).clicked() { let _ = open::that("https://cloud.google.com/sdk/docs/install"); }
                }
                if button(ui, p, Some(Icon::External), t("conn.enable_api"), 0, 0.0, 28.0).clicked() { let _ = open::that("https://console.cloud.google.com/apis/library/aiplatform.googleapis.com"); }
                if button(ui, p, Some(Icon::External), t("conn.billing"), 0, 0.0, 28.0).clicked() { let _ = open::that("https://console.cloud.google.com/billing"); }
                if button(ui, p, Some(Icon::External), t("conn.iam"), 0, 0.0, 28.0).clicked() { let _ = open::that("https://console.cloud.google.com/iam-admin/iam"); }
            });
            hint(ui, p, t("conn.vertex_hint"));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "conn-model", t("conn.model"), true) {
            ui.add_space(6.0);
            let before = (s.model.clone(), s.source_lang.clone(), s.target_lang.clone(), s.echo_target, s.src_asr);
            // модель: картки з каталогу (найновіша перша), власна назва в «Додатково»
            let list = crate::catalog::list("live_translate");
            let known = list.iter().any(|c| c.id == s.model);
            for (i, c) in list.iter().enumerate() {
                let sel = s.model == c.id;
                let mut badges: Vec<String> = vec![];
                if i == 0 { badges.push(t("conn.m_latest").into()); }
                badges.push(t(if c.id.contains("preview") { "conn.m_preview" } else { "conn.m_stable" }).into());
                if c.new { badges.push(t("cat.new").into()); }
                if let Some(m) = crate::catalog::per_min(&c.id) { badges.push(tf("vt.per_min", &[&m])); }
                let r = ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    let rr = ui.radio(sel, RichText::new(&c.label).font(semibold(13.0)).color(p.text));
                    ui.label(RichText::new(&c.id).font(mono(11.5)).color(p.text3));
                    ui.label(RichText::new(badges.join(" · ")).font(ui_font(11.5)).color(if i == 0 { p.accent } else { p.text2 }));
                    rr
                }).inner;
                if r.clicked() { s.model = c.id.clone(); }
            }
            if !known {
                ui.label(RichText::new(tf("conn.m_custom_now", &[&s.model])).font(ui_font(12.0)).color(p.warn));
            }
            ui.add_space(8.0);
            // мови входу й виходу задаються явно: вхід потрібен для точного розпізнавання оригіналу
            row(ui, p, t("conn.lang_in"), |ui| {
                lang_combo(ui, "lang-src", &mut s.source_lang);
                if button(ui, p, Some(Icon::Swap), "", 0, 34.0, 28.0).on_hover_text(t("conn.swap")).clicked() {
                    std::mem::swap(&mut s.source_lang, &mut s.target_lang);
                }
            });
            row(ui, p, t("conn.lang_out"), |ui| lang_combo(ui, "lang-tgt", &mut s.target_lang));
            if s.source_lang == s.target_lang {
                ui.label(RichText::new(t("conn.lang_same")).font(ui_font(12.0)).color(p.warn));
            }
            hint(ui, p, &tf("conn.langs_hint", &[&crate::langs::label(&s.source_lang), &crate::langs::label(&s.target_lang)]));
            row(ui, p, "", |ui| ui.checkbox(&mut s.src_asr, tf("conn.src_asr", &[&crate::langs::native(&s.source_lang)])));
            hint(ui, p, t("conn.src_asr_hint"));
            row(ui, p, "", |ui| ui.checkbox(&mut s.echo_target, t("conn.echo")));
            row(ui, p, t("instr.voice"), |ui| ui.add(egui::TextEdit::singleline(&mut s.voice_name).hint_text(t("instr.voice_hint")).desired_width(180.0)));
            hint(ui, p, t("instr.voice_note"));
            // додатково: власна модель і версія API
            egui::CollapsingHeader::new(RichText::new(t("conn.advanced")).font(ui_font(12.5)).color(p.text2)).id_salt("conn-adv").show(ui, |ui| {
                let mut custom = s.model.clone();
                row(ui, p, t("conn.m_custom"), |ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut custom).font(mono(12.0)).desired_width(ui.available_width()));
                    if r.lost_focus() && !custom.trim().is_empty() { s.model = custom.trim().to_string(); }
                });
                row(ui, p, t("conn.api_version"), |ui| {
                    egui::ComboBox::from_id_salt("apiv").width(110.0).selected_text(if s.api_version.is_empty() { "auto" } else { &s.api_version })
                        .show_ui(ui, |ui| {
                            for v in ["", "v1beta", "v1alpha", "v1beta1", "v1"] {
                                ui.selectable_value(&mut s.api_version, v.to_string(), if v.is_empty() { "auto" } else { v });
                            }
                        });
                });
            });
            ui.add_space(6.0);
            row(ui, p, "", |ui| {
                if button(ui, p, Some(Icon::Plug), t("conn.test"), 1, 0.0, 30.0).clicked() {
                    self.sh.secrets.set(GEMINI_KEY, &self.gemini_key);
                    self.sh.secrets.set(VERTEX_KEY, &self.vertex_key);
                    test_connection(&self.sh, s.effective());
                }
            });
            // зміна моделі чи мов посеред розмови: сесія перезапускається з новими налаштуваннями
            if before != (s.model.clone(), s.source_lang.clone(), s.target_lang.clone(), s.echo_target, s.src_asr) && self.sh.is_running() {
                *self.sh.settings.lock().unwrap() = s.clone();
                self.sh.restart_running();
            }
            ui.add_space(8.0);
        }
        if section_header(ui, p, "conn-instr", t("instr.title"), true) {
            ui.add_space(6.0);
            self.instructions_section(ui, p, &mut s);
            ui.add_space(8.0);
        }
        *self.sh.settings.lock().unwrap() = s;
    }

    fn instructions_section(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        use std::hash::{Hash, Hasher};
        row(ui, p, "", |ui| ui.checkbox(&mut s.instructions_enabled, t("instr.enabled")));
        hint(ui, p, t("instr.about"));
        if s.model.contains("3.5") {
            ui.label(RichText::new(t("instr.legacy_model")).font(ui_font(11.5)).color(p.warn));
        }
        let (a, b) = (s.source_lang.to_uppercase(), s.target_lang.to_uppercase());
        ui.add_enabled_ui(s.instructions_enabled, |ui| {
            for rev in [false, true] {
                let (from, to) = if rev { (&b, &a) } else { (&a, &b) };
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tf("instr.text_dir", &[from, to])).font(ui_font(12.5)).color(p.text2));
                    let field = if rev { &mut s.instructions_text_rev } else { &mut s.instructions_text };
                    if field.trim().is_empty() && button(ui, p, None, t("instr.template"), 0, 0.0, 24.0).clicked() {
                        *field = tf("instr.template_text", &[from, to]);
                    }
                });
                let field = if rev { &mut s.instructions_text_rev } else { &mut s.instructions_text };
                ui.add(egui::TextEdit::multiline(field).hint_text(t("instr.text_hint"))
                    .desired_rows(3).desired_width(ui.available_width()));
            }
            ui.add_space(6.0);
            ui.label(RichText::new(tf("instr.glossary", &[&a, &b])).font(ui_font(12.5)).color(p.text2));
            ui.add(egui::TextEdit::multiline(&mut s.glossary_text).hint_text(t("instr.glossary_hint"))
                .font(mono(12.0)).desired_rows(4).desired_width(ui.available_width()));
            row(ui, p, t("instr.file"), |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.glossary_file).desired_width(ui.available_width() - 180.0));
                if button(ui, p, None, t("btn.choose"), 0, 0.0, 26.0).clicked() {
                    if let Some(f) = rfd::FileDialog::new().add_filter(t("instr.file_filter"), &["txt", "csv", "tsv", "tab"]).pick_file() {
                        s.glossary_file = f.display().to_string();
                        self.instr_cache = None;
                    }
                }
                if !s.glossary_file.is_empty() && button(ui, p, None, t("instr.clear"), 0, 0.0, 26.0).clicked() {
                    s.glossary_file.clear();
                }
            });
            hint(ui, p, t("instr.file_hint"));
        });
        if !s.instructions_enabled {
            return;
        }
        // зібрана інструкція для обраного в перегляді напрямку
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.instr_preview, t("instr.preview"));
            if self.instr_preview {
                ui.radio_value(&mut self.instr_preview_rev, false, format!("{a} → {b}"));
                ui.radio_value(&mut self.instr_preview_rev, true, format!("{b} → {a}"));
            }
        });
        let rev = if self.instr_preview { self.instr_preview_rev } else { s.is_reverse() };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&s.instructions_text, &s.instructions_text_rev, &s.glossary_text, &s.glossary_file, &s.source_lang, &s.target_lang, rev).hash(&mut h);
        if let Ok(m) = std::fs::metadata(s.glossary_file.trim()) { m.modified().ok().hash(&mut h); m.len().hash(&mut h); }
        let key = h.finish();
        if self.instr_cache.as_ref().map(|c| c.0) != Some(key) {
            let (text, info) = s.instruction_preview(rev);
            self.instr_cache = Some((key, text, info));
        }
        let (_, text, info) = self.instr_cache.as_ref().unwrap();
        if !text.is_empty() {
            let (f, t2) = if rev { (&b, &a) } else { (&a, &b) };
            let col = if info.approx_tokens() > 2500 || info.truncated { p.warn } else { p.text3 };
            ui.label(RichText::new(tf("instr.stats", &[f, t2, &info.chars, &info.approx_tokens(), &info.terms, &info.keep, &info.file_sections]))
                .font(ui_font(11.5)).color(col));
            if info.approx_tokens() > 2500 { hint(ui, p, t("instr.too_long")); }
            if info.truncated { ui.label(RichText::new(tf("instr.truncated", &[&crate::config::INSTRUCTION_MAX_CHARS])).font(ui_font(11.5)).color(p.warn)); }
            if self.instr_preview {
                let mut shown = text.clone();
                ui.add(egui::TextEdit::multiline(&mut shown).font(mono(11.5)).interactive(false)
                    .desired_rows(8).desired_width(ui.available_width()));
            }
        }
        if let Some(e) = &info.file_error {
            ui.label(RichText::new(tf("instr.file_error", &[e])).font(ui_font(11.5)).color(p.err));
        }
    }

    // ---------------------------------------------------------------- аудіо
    fn page_audio(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        let (inputs, outputs) = (self.inputs.clone(), self.outputs.clone());
        let sh = self.sh.clone();
        let running = sh.is_running();
        let mut refresh = false;
        if section_header(ui, p, "aud-src", t("aud.source"), true) {
            ui.add_space(6.0);
            let kinds = [("device", t("aud.k_device").to_string()), ("system", t("aud.k_system").to_string()),
                         ("loopback", t("aud.k_loopback").to_string()), ("file", t("aud.k_file").to_string())];
            row(ui, p, t("aud.kind"), |ui| segmented(ui, p, &mut s.input_kind, &kinds, None));
            match s.input_kind.as_str() {
                "system" => {
                    hint(ui, p, t("sys.hint"));
                    row(ui, p, t("sys.duck"), |ui| {
                        let o = [("off", t("sys.duck_off").to_string()), ("speech", t("sys.duck_speech").to_string()),
                                 ("always", t("sys.duck_always").to_string())];
                        segmented(ui, p, &mut s.sys_duck_mode, &o, None)
                    });
                    if s.sys_duck_mode != "off" {
                        row(ui, p, t("sys.level"), |ui| pct_slider(ui, p, &mut s.sys_duck_level, crate::winmix::MIN_DUCK, 1.0));
                    }
                    row(ui, p, "", |ui| {
                        let busy = self.duck_test.lock().unwrap().as_deref() == Some("…");
                        if ui.add_enabled(!busy, egui::Button::new(t("sys.test"))).clicked() {
                            *self.duck_test.lock().unwrap() = Some("…".into());
                            let (out, level, ctx) = (self.duck_test.clone(), s.sys_duck_level, ui.ctx().clone());
                            std::thread::spawn(move || {
                                let r = match crate::winmix::test_duck(level, 3.0) {
                                    Ok(v) if v.is_empty() => t("sys.test_none").to_string(),
                                    Ok(v) => tf("sys.test_ok", &[&v.join(", ")]),
                                    Err(e) => e,
                                };
                                *out.lock().unwrap() = Some(r);
                                ctx.request_repaint();
                            });
                        }
                    });
                    if let Some(r) = self.duck_test.lock().unwrap().clone() {
                        hint(ui, p, if r == "…" { t("sys.testing") } else { &r });
                    }
                    if let Some((progs, applied)) = crate::winmix::current() {
                        hint(ui, p, &tf("sys.now", &[&format!("{:.0}", applied * 100.0), &if progs.is_empty() { "—".to_string() } else { progs.join(", ") }]));
                    }
                    hint(ui, p, t("sys.duck_hint"));
                }
                "loopback" => {
                    row(ui, p, t("aud.output_dev"), |ui| Self::device_combo(ui, "loop", &mut s.loopback_device, &outputs, &[(DEV_DEFAULT, "aud.default")]));
                    hint(ui, p, t("aud.loopback"));
                }
                "file" => {
                    row(ui, p, t("aud.file_path"), |ui| {
                        ui.add(egui::TextEdit::singleline(&mut s.input_file).desired_width(ui.available_width() - 90.0));
                        if button(ui, p, None, t("btn.choose"), 0, 0.0, 26.0).clicked() {
                            if let Some(f) = rfd::FileDialog::new().add_filter("Audio", &["wav", "mp3", "flac", "ogg", "m4a", "aac"]).pick_file() {
                                s.input_file = f.display().to_string();
                            }
                        }
                    });
                    row(ui, p, "", |ui| {
                        ui.checkbox(&mut s.file_loop, t("aud.file_loop"));
                        ui.checkbox(&mut s.file_play_source, t("aud.file_hear"));
                    });
                    row(ui, p, t("aud.volume"), |ui| ui.add(egui::Slider::new(&mut s.file_source_volume, 0.0..=1.0).show_value(false)));
                }
                _ => {
                    row(ui, p, t("aud.input_dev"), |ui| Self::device_combo(ui, "in", &mut s.input_device, &inputs, &[(DEV_DEFAULT, "aud.default")]));
                }
            }
            row(ui, p, t("aud.channel"), |ui| {
                let ch = [("mix", "L+R".to_string()), ("left", "L".to_string()), ("right", "R".to_string())];
                segmented(ui, p, &mut s.input_channel, &ch, None);
            });
            row(ui, p, t("aud.gain"), |ui| ui.add(egui::Slider::new(&mut s.input_gain_db, -20.0..=30.0).step_by(0.5).suffix(" dB")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.agc_enabled, t("aud.agc")));
            if s.agc_enabled {
                row(ui, p, t("aud.agc_max"), |ui| ui.add(egui::Slider::new(&mut s.agc_max_gain_db, 6.0..=30.0).step_by(1.0).suffix(" dB")));
            }
            hint(ui, p, t("aud.agc_hint"));
            row(ui, p, "", |ui| {
                if button(ui, p, Some(Icon::Refresh), t("btn.refresh_devices"), 0, 0.0, 26.0).clicked() { refresh = true; }
                if button(ui, p, Some(Icon::External), "VB-Audio Cable", 0, 0.0, 26.0).clicked() { let _ = open::that("https://vb-audio.com/Cable/"); }
            });
            hint(ui, p, t("aud.vbcable_hint"));
            ui.add_space(8.0);
        }
        if s.input_kind != "system" && section_header(ui, p, "aud-pass", t("pass.title"), s.pass_enabled) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.pass_enabled, t("pass.enable")));
            if s.pass_enabled {
                row(ui, p, t("pass.voice"), |ui| pct_slider(ui, p, &mut s.pass_voice, 0.0, 1.0));
                row(ui, p, t("pass.bg"), |ui| pct_slider(ui, p, &mut s.pass_bg, 0.0, 1.5));
            }
            if !crate::voicefx::AVAILABLE {
                hint(ui, p, t("pass.no_model"));
            }
            hint(ui, p, t("pass.hint"));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "aud-out", t("aud.voice"), true) {
            ui.add_space(6.0);
            row(ui, p, t("aud.main_out"), |ui| {
                let w = ui.available_width() - 34.0;
                ui.scope(|ui| { ui.set_max_width(w); Self::device_combo(ui, "out", &mut s.output_device, &outputs, &[(DEV_DEFAULT, "aud.default"), (DEV_NONE, "aud.none")]); });
                if icon_button(ui, p, Icon::Tone, 28.0, false, t("btn.test_tone")).clicked() { test_tone(&sh, s.output_device.clone()); }
            });
            row(ui, p, t("aud.volume"), |ui| ui.add(egui::Slider::new(&mut s.output_volume, 0.0..=1.5).show_value(false)));
            row(ui, p, t("aud.monitor"), |ui| {
                let w = ui.available_width() - 34.0;
                ui.scope(|ui| { ui.set_max_width(w); Self::device_combo(ui, "mon", &mut s.monitor_device, &outputs, &[(DEV_NONE, "aud.none"), (DEV_DEFAULT, "aud.default")]); });
                if icon_button(ui, p, Icon::Tone, 28.0, false, t("btn.test_tone")).clicked() { test_tone(&sh, s.monitor_device.clone()); }
            });
            row(ui, p, t("aud.volume"), |ui| ui.add(egui::Slider::new(&mut s.monitor_volume, 0.0..=1.5).show_value(false)));
            row(ui, p, t("aud.backlog"), |ui| ui.add(egui::Slider::new(&mut s.max_voice_backlog_s, 0.0..=20.0).step_by(0.5).suffix(" s")));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "aud-rev", t("aud.reverse"), false) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.add_enabled(!running, egui::Checkbox::new(&mut s.parallel_reverse, t("aud.parallel"))));
            if s.parallel_reverse { hint(ui, p, t("aud.parallel_hint")); }
            row(ui, p, t("aud.rev_src"), |ui| Self::device_combo(ui, "rin", &mut s.reverse_input_device, &inputs, &[(DEV_SAME, "aud.same"), (DEV_DEFAULT, "aud.default")]));
            row(ui, p, t("aud.voice"), |ui| {
                let w = ui.available_width() - 34.0;
                ui.scope(|ui| { ui.set_max_width(w); Self::device_combo(ui, "rout", &mut s.reverse_output_device, &outputs, &[(DEV_SAME, "aud.same"), (DEV_DEFAULT, "aud.default"), (DEV_NONE, "aud.none")]); });
                if icon_button(ui, p, Icon::Tone, 28.0, false, t("btn.test_tone")).clicked() {
                    let d = if s.reverse_output_device == DEV_SAME { s.output_device.clone() } else { s.reverse_output_device.clone() };
                    test_tone(&sh, d);
                }
            });
            row(ui, p, t("aud.monitor"), |ui| Self::device_combo(ui, "rmon", &mut s.reverse_monitor_device, &outputs, &[(DEV_SAME, "aud.same"), (DEV_NONE, "aud.none"), (DEV_DEFAULT, "aud.default")]));
            // окремий голос для мого перекладу, щоб у двох напрямках не звучав той самий
            row(ui, p, t("aud.rev_voice"), |ui| {
                let shown = match s.voice_name_rev.trim() {
                    "=" => t("aud.rev_voice_same").to_string(),
                    "" => t("aud.rev_voice_speaker").to_string(),
                    v => v.to_string(),
                };
                egui::ComboBox::from_id_salt("rvoice").width(ui.available_width().min(260.0)).selected_text(shown).show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.voice_name_rev, "=".to_string(), t("aud.rev_voice_same"));
                    ui.selectable_value(&mut s.voice_name_rev, String::new(), t("aud.rev_voice_speaker"));
                    ui.separator();
                    for v in &crate::catalog::voices() {
                        ui.selectable_value(&mut s.voice_name_rev, v.to_string(), v.as_str());
                    }
                });
            });
            if s.voice_name_rev.trim() == "=" && !s.voice_name.trim().is_empty() {
                hint(ui, p, &tf("aud.rev_voice_warn", &[&s.voice_name.trim()]));
            }
            hint(ui, p, t("aud.rev_hint"));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "aud-vmic", t("vmic.title"), s.vmic_enabled) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.vmic_enabled, t("vmic.enable")));
            let auto = audio::find_virtual_cable(&outputs);
            row(ui, p, t("vmic.device"), |ui| {
                let shown = if s.vmic_device.is_empty() {
                    match &auto { Some(d) => tf("vmic.auto", &[d]), None => t("vmic.auto_none").to_string() }
                } else { s.vmic_device.clone() };
                egui::ComboBox::from_id_salt("vmic").width(ui.available_width() - 4.0).selected_text(shown).truncate().show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.vmic_device, String::new(), t("vmic.auto_label"));
                    ui.separator();
                    for d in &outputs { ui.selectable_value(&mut s.vmic_device, d.clone(), d); }
                });
            });
            let cable = if s.vmic_device.is_empty() { auto.clone() } else { Some(s.vmic_device.clone()) };
            match &cable {
                Some(d) => hint(ui, p, &tf("vmic.hint", &[&d.replace("Input", "Output")])),
                None => {
                    hint(ui, p, t("vmic.install_hint"));
                    row(ui, p, "", |ui| {
                        if button(ui, p, Some(Icon::External), "VB-Audio Cable", 0, 0.0, 26.0).clicked() { let _ = open::that("https://vb-audio.com/Cable/"); }
                    });
                }
            }
            row(ui, p, t("vmic.route"), |ui| {
                let o = [("reverse", t("vmic.route_reverse").to_string()), ("both", t("vmic.route_both").to_string())];
                segmented(ui, p, &mut s.vmic_route, &o, None)
            });
            row(ui, p, t("vmic.volume"), |ui| ui.add(egui::Slider::new(&mut s.vmic_volume, 0.0..=1.5).show_value(false)));
            ui.add_space(4.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.vmic_own_voice, t("vmic.own")));
            row(ui, p, t("vmic.own_device"), |ui| Self::device_combo(ui, "vmic_own", &mut s.vmic_own_device, &inputs, &[(DEV_DEFAULT, "aud.default")]));
            row(ui, p, t("vmic.own_volume"), |ui| ui.add(egui::Slider::new(&mut s.vmic_own_volume, 0.0..=1.5).show_value(false)));
            row(ui, p, t("vmic.own_reverse"), |ui| ui.add(egui::Slider::new(&mut s.vmic_own_reverse, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0))));
            row(ui, p, "", |ui| ui.checkbox(&mut s.vmic_duck, t("vmic.duck")));
            hint(ui, p, t("vmic.note"));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "aud-eco", t("aud.economy"), false) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.gate_enabled, t("aud.gate")));
            row(ui, p, t("aud.gate_db"), |ui| ui.add(egui::Slider::new(&mut s.gate_threshold_db, -80.0..=-10.0).suffix(" dB")));
            row(ui, p, t("aud.gate_hang"), |ui| ui.add(egui::Slider::new(&mut s.gate_hang_ms, 200..=5000).suffix(" ms")));
            row(ui, p, t("aud.in_buffer"), |ui| ui.add(egui::Slider::new(&mut s.max_input_buffer_s, 5.0..=120.0).suffix(" s")));
            ui.add_space(8.0);
        }
        *self.sh.ctrl.volumes.lock().unwrap() = crate::controller::Volumes::from(&s);
        *self.sh.settings.lock().unwrap() = s;
        if refresh {
            self.refresh_devices();
        }
    }

    // ---------------------------------------------------------------- субтитри
    fn page_subtitles(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        let monitor = ui.ctx().input(|i| i.viewport().monitor_size).unwrap_or(Vec2::new(1920.0, 1080.0));
        let sh = self.sh.clone();
        if section_header(ui, p, "sub-mode", t("sm.h"), true) {
            ui.add_space(6.0);
            let modes = [("live", t("sm.live").to_string()), ("blocks", t("sm.blocks").to_string()), ("reviewed", t("sm.reviewed").to_string())];
            row(ui, p, t("sm.mode"), |ui| segmented(ui, p, &mut s.overlay_mode, &modes, None));
            hint(ui, p, match s.overlay_mode.as_str() { "blocks" => t("sm.blocks_hint"), "reviewed" => t("sm.reviewed_hint"), _ => t("sm.live_hint") });
            if s.overlay_mode != "live" {
                row(ui, p, t("sm.chars"), |ui| ui.add(egui::Slider::new(&mut s.cue_chars, 24..=80)));
                row(ui, p, t("sm.cps"), |ui| ui.add(egui::Slider::new(&mut s.cue_cps, 8.0..=30.0).step_by(0.5)));
                hint(ui, p, t("sm.timing_hint"));
            }
            row(ui, p, t("sm.hints"), |ui| ui.add(egui::TextEdit::multiline(&mut s.rev_hints).hint_text(t("sm.hints_ph")).desired_rows(3).desired_width(ui.available_width())));
            row(ui, p, "", |ui| ui.checkbox(&mut s.cap_vocab, t("sm.vocab")));
            hint(ui, p, t("sm.hints_hint"));
            if s.overlay_mode == "reviewed" {
                row(ui, p, t("sm.model"), |ui| transcribe_page::model_combo(ui, p, "rev-model", &mut s.rev_model, "text"));
                row(ui, p, "", |ui| ui.checkbox(&mut s.rev_search, t("sm.search")));
                row(ui, p, t("sm.delay"), |ui| ui.add(egui::Slider::new(&mut s.rev_delay_s, 2.0..=20.0).step_by(0.5).suffix(" s")));
                let auto = self.sh.live.lock().unwrap().auto_glossary.clone();
                if !auto.is_empty() {
                    row(ui, p, t("sm.auto"), |ui| {
                        ui.vertical(|ui| {
                            ui.add(egui::Label::new(RichText::new(&auto).font(ui_font(12.0)).color(p.text2)).wrap());
                            if ui.small_button(t("sm.auto_add")).clicked() {
                                let add = auto.lines().last().unwrap_or("").to_string();
                                s.rev_hints = format!("{}\n{add}", s.rev_hints.trim()).trim().to_string();
                            }
                        });
                    });
                }
                hint(ui, p, t("sm.auto_hint"));
                if self.sh.secrets.get(GEMINI_KEY).is_empty() { hint(ui, p, t("spk.need_key")); }
            }
            ui.add_space(8.0);
        }
        if section_header(ui, p, "sub-style", t("sub.style"), true) {
            ui.add_space(8.0);
            // мініатюри стилів
            let w = ((ui.available_width() - 8.0) / 2.0).floor();
            egui::Grid::new("presets").num_columns(2).spacing(Vec2::new(8.0, 8.0)).show(ui, |ui| {
                for (k, pr) in PRESETS.iter().enumerate() {
                    let name = if i18n::lang() == Lang::En { pr.name_en } else { pr.name_uk };
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::click());
                    let painter = ui.painter();
                    let bgc = parse_hex(pr.bg);
                    let checker = if pr.bg_alpha < 0.5 { Color32::from_rgb(0x55, 0x65, 0x78) } else { Color32::TRANSPARENT };
                    painter.rect_filled(r, 0.0, checker);
                    painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(bgc[0], bgc[1], bgc[2], (pr.bg_alpha * 255.0) as u8));
                    let fgc = parse_hex(pr.fg);
                    let galley = painter.layout_no_wrap("Аа Bb".into(), semibold(15.0), Color32::from_rgb(fgc[0], fgc[1], fgc[2]));
                    let pos = Pos2::new(r.left() + 10.0, r.top() + 5.0);
                    if pr.outline_px > 0.0 {
                        let oc = parse_hex(pr.outline_fg);
                        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0)] {
                            painter.galley_with_override_text_color(pos + Vec2::new(dx, dy) * 1.5, galley.clone(), Color32::from_rgb(oc[0], oc[1], oc[2]));
                        }
                    }
                    painter.galley(pos, galley, Color32::WHITE);
                    let label_col = if pr.bg_alpha > 0.5 && (bgc[0] as u32 + bgc[1] as u32 + bgc[2] as u32) > 500 { Color32::from_gray(60) } else { Color32::from_gray(210) };
                    painter.text(Pos2::new(r.left() + 10.0, r.bottom() - 5.0), Align2::LEFT_BOTTOM, name, ui_font(10.5), label_col);
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0_f32, if resp.hovered() { p.accent } else { p.border }), egui::StrokeKind::Inside);
                    if resp.clicked() { s.apply_preset(pr); }
                    if k % 2 == 1 { ui.end_row(); }
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if button(ui, p, Some(Icon::Subtitles), t("sub.test"), 0, 0.0, 28.0).clicked() {
                    let mut l = sh.live.lock().unwrap();
                    l.ov_lines[0].push_back(t("sub.sample_src").into());
                    l.ov_lines[1].push_back(t("sub.sample_tgt").into());
                    l.ov_partial = ["The second phrase is still".into(), t("sub.sample_partial").into()];
                    l.ov_last_update = std::time::Instant::now();
                    s.overlay_enabled = true;
                }
                if button(ui, p, Some(Icon::Close), t("sub.clear"), 0, 0.0, 28.0).clicked() { sh.live.lock().unwrap().clear_text(); }
            });
            ui.add_space(8.0);
        }
        let fonts = self.fonts.clone();
        if section_header(ui, p, "sub-text", t("sub.text"), true) {
            ui.add_space(6.0);
            row(ui, p, t("sub.font"), |ui| {
                egui::ComboBox::from_id_salt("font").width(ui.available_width() - 4.0).selected_text(&s.overlay_font).show_ui(ui, |ui| {
                    for f in fonts.iter() { ui.selectable_value(&mut s.overlay_font, f.clone(), f); }
                });
            });
            row(ui, p, t("sub.size"), |ui| ui.add(egui::Slider::new(&mut s.overlay_font_size, 12.0..=96.0).step_by(1.0).suffix(" px")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.overlay_bold, t("sub.bold")));
            row(ui, p, t("sub.colour"), |ui| Self::colour(ui, &mut s.overlay_fg));
            row(ui, p, t("sub.text_alpha"), |ui| ui.add(egui::Slider::new(&mut s.overlay_text_alpha, 0.3..=1.0).show_value(false)));
            row(ui, p, t("sub.align"), |ui| {
                let opts = [("left", t("sub.left").to_string()), ("center", t("sub.center").to_string()), ("right", t("sub.right").to_string())];
                segmented(ui, p, &mut s.overlay_align, &opts, None)
            });
            row(ui, p, t("sub.lines"), |ui| ui.add(egui::Slider::new(&mut s.overlay_lines, 1..=8)));
            row(ui, p, t("sub.spacing"), |ui| ui.add(egui::Slider::new(&mut s.overlay_line_spacing, 0.0..=30.0).suffix(" px")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.overlay_show_partial, t("sub.partial")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.overlay_partial_dim, t("sub.partial_dim")));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "sub-fx", t("sub.effects"), true) {
            ui.add_space(6.0);
            row(ui, p, t("sub.outline"), |ui| ui.add(egui::Slider::new(&mut s.overlay_outline_px, 0.0..=6.0).step_by(0.5).suffix(" px")));
            row(ui, p, t("sub.outline_colour"), |ui| Self::colour(ui, &mut s.overlay_outline_fg));
            row(ui, p, "", |ui| ui.checkbox(&mut s.overlay_shadow, t("sub.shadow")));
            row(ui, p, t("sub.bg"), |ui| Self::colour(ui, &mut s.overlay_bg));
            row(ui, p, t("sub.bg_alpha"), |ui| ui.add(egui::Slider::new(&mut s.overlay_bg_alpha, 0.0..=1.0).show_value(false)));
            row(ui, p, t("sub.padding"), |ui| ui.add(egui::Slider::new(&mut s.overlay_padding, 0.0..=60.0).suffix(" px")));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "sub-src", t("sub.source"), false) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.overlay_show_source, t("sub.show_source")));
            row(ui, p, t("sub.position"), |ui| {
                let opts = [("above", t("sub.above").to_string()), ("below", t("sub.below").to_string())];
                segmented(ui, p, &mut s.overlay_source_pos, &opts, None)
            });
            row(ui, p, t("sub.source_colour"), |ui| Self::colour(ui, &mut s.overlay_source_fg));
            row(ui, p, t("sub.source_scale"), |ui| ui.add(egui::Slider::new(&mut s.overlay_source_scale, 0.4..=1.0).show_value(false)));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "sub-win", t("sub.window"), false) {
            ui.add_space(6.0);
            row(ui, p, t("sub.width"), |ui| ui.add(egui::Slider::new(&mut s.overlay_width, 400.0..=3000.0).step_by(10.0).suffix(" px")));
            row(ui, p, t("sub.position"), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (k, w) in [("sub.bottom", 0u8), ("sub.top", 1), ("sub.middle", 2)] {
                    if button(ui, p, None, t(k), 0, 0.0, 26.0).clicked() { overlay::place_preset(&mut s, monitor, w); }
                }
            });
            row(ui, p, t("sub.clear_after"), |ui| ui.add(egui::Slider::new(&mut s.overlay_clear_after_s, 0.0..=60.0).suffix(" s")));
            row(ui, p, t("sub.line_timeout"), |ui| ui.add(egui::Slider::new(&mut s.line_timeout_s, 0.5..=10.0).step_by(0.1).suffix(" s")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.overlay_click_through, t("sub.click_through")));
            hint(ui, p, t("sub.mouse_hint"));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "sub-panel", t("sub.panel"), false) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.floating_enabled, t("sub.panel_show")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.floating_show_rotation, t("sub.panel_rot")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.floating_show_cost, t("sub.panel_cost")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.floating_show_elapsed, t("sub.panel_time")));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "sub-mqtt", t("mq.title"), false) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.mqtt_enabled, t("mq.enabled")));
            row(ui, p, t("mq.host"), |ui| ui.add(egui::TextEdit::singleline(&mut s.mqtt_host).hint_text("broker.example.org").desired_width(ui.available_width())));
            row(ui, p, t("mq.port"), |ui| ui.add(egui::DragValue::new(&mut s.mqtt_port).range(1..=65535)));
            row(ui, p, "", |ui| {
                let was = s.mqtt_tls;
                ui.checkbox(&mut s.mqtt_tls, t("mq.tls"));
                if s.mqtt_tls != was { s.mqtt_port = if s.mqtt_tls { 8883 } else { 1883 }; }
            });
            row(ui, p, t("mq.user"), |ui| ui.add(egui::TextEdit::singleline(&mut s.mqtt_user).desired_width(ui.available_width())));
            row(ui, p, t("mq.password"), |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.mqtt_password).password(true).hint_text(t("mq.password_hint")).desired_width(ui.available_width()));
                if r.lost_focus() || r.changed() {
                    self.sh.secrets.set(crate::mqtt::PASSWORD_SECRET, &self.mqtt_password);
                }
            });
            row(ui, p, t("mq.topic"), |ui| ui.add(egui::TextEdit::singleline(&mut s.mqtt_topic).font(mono(12.0)).desired_width(ui.available_width())));
            row(ui, p, t("mq.client"), |ui| ui.add(egui::TextEdit::singleline(&mut s.mqtt_client_id).hint_text("strila-…").desired_width(ui.available_width())));
            let q = [("0", "0".to_string()), ("1", "1".to_string()), ("2", "2".to_string())];
            let mut qs = s.mqtt_qos.to_string();
            row(ui, p, t("mq.qos"), |ui| segmented(ui, p, &mut qs, &q, None));
            s.mqtt_qos = qs.parse().unwrap_or(0);
            row(ui, p, t("mq.filter"), |ui| mqtt_filter_combo(ui, "mq1-filter", &mut s.mqtt_filter));
            row(ui, p, "", |ui| ui.checkbox(&mut s.mqtt_partials, t("mq.partials")));
            let busy = self.tool_busy.load(std::sync::atomic::Ordering::Relaxed);
            if ui.add_enabled(!busy && !s.mqtt_host.trim().is_empty(), egui::Button::new(t("mq.test"))).clicked() {
                let cfg = crate::mqtt::MqttCfg::from_settings(&s, self.mqtt_password.clone());
                self.tool_task(move |_| crate::mqtt::test(cfg).map(|_| t("mq.ok").to_string()));
            }
            let msg = self.tool_msg.lock().unwrap().clone();
            if !msg.is_empty() { hint(ui, p, &msg); }
            hint(ui, p, t("mq.hint"));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "sub-mqtt2", t("mq.title2"), false) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.mqtt2_enabled, t("mq.enabled2")));
            row(ui, p, t("mq.host"), |ui| ui.add(egui::TextEdit::singleline(&mut s.mqtt2_host).hint_text("broker2.example.org").desired_width(ui.available_width())));
            row(ui, p, t("mq.port"), |ui| ui.add(egui::DragValue::new(&mut s.mqtt2_port).range(1..=65535)));
            row(ui, p, "", |ui| {
                let was = s.mqtt2_tls;
                ui.checkbox(&mut s.mqtt2_tls, t("mq.tls"));
                if s.mqtt2_tls != was { s.mqtt2_port = if s.mqtt2_tls { 8883 } else { 1883 }; }
            });
            row(ui, p, t("mq.user"), |ui| ui.add(egui::TextEdit::singleline(&mut s.mqtt2_user).desired_width(ui.available_width())));
            row(ui, p, t("mq.password"), |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.mqtt2_password).password(true).hint_text(t("mq.password_hint")).desired_width(ui.available_width()));
                if r.lost_focus() || r.changed() {
                    self.sh.secrets.set(crate::mqtt::PASSWORD_SECRET2, &self.mqtt2_password);
                }
            });
            row(ui, p, t("mq.topic"), |ui| ui.add(egui::TextEdit::singleline(&mut s.mqtt2_topic).font(mono(12.0)).desired_width(ui.available_width())));
            row(ui, p, t("mq.client"), |ui| ui.add(egui::TextEdit::singleline(&mut s.mqtt2_client_id).hint_text("strila-…").desired_width(ui.available_width())));
            row(ui, p, t("mq.filter"), |ui| mqtt_filter_combo(ui, "mq2-filter", &mut s.mqtt2_filter));
            let busy = self.tool_busy.load(std::sync::atomic::Ordering::Relaxed);
            if ui.add_enabled(!busy && !s.mqtt2_host.trim().is_empty(), egui::Button::new(t("mq.test"))).clicked() {
                let cfg = crate::mqtt::MqttCfg::second(&s, self.mqtt2_password.clone());
                self.tool_task(move |_| crate::mqtt::test(cfg).map(|_| t("mq.ok").to_string()));
            }
            hint(ui, p, t("mq.hint2"));
            ui.add_space(8.0);
        }
        *self.sh.settings.lock().unwrap() = s;
    }

    // ---------------------------------------------------------------- сесії
    fn page_session(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        if section_header(ui, p, "ses-long", t("ses.long"), true) {
            ui.add_space(6.0);
            row(ui, p, t("ses.strategy"), |ui| {
                let o = [("overlap", "Overlap".to_string()), ("resume", "Resume".to_string())];
                segmented(ui, p, &mut s.session_strategy, &o, None)
            });
            hint(ui, p, if s.session_strategy == "overlap" { t("ses.overlap") } else { t("ses.resume") });
            row(ui, p, "", |ui| ui.checkbox(&mut s.use_compression, t("ses.compression")));
            row(ui, p, t("ses.soft"), |ui| ui.add(egui::Slider::new(&mut s.rotate_soft_min, 1.0..=9.5).step_by(0.1).suffix(" min")));
            row(ui, p, t("ses.hard"), |ui| ui.add(egui::Slider::new(&mut s.rotate_hard_min, 1.0..=9.8).step_by(0.1).suffix(" min")));
            row(ui, p, t("ses.drain"), |ui| ui.add(egui::Slider::new(&mut s.overlap_drain_s, 0.5..=10.0).step_by(0.5).suffix(" s")));
            row(ui, p, t("ses.silence"), |ui| ui.add(egui::Slider::new(&mut s.silence_db, -80.0..=-10.0).suffix(" dB")));
            ui.add_space(8.0);
        }
        if section_header(ui, p, "ses-timer", t("tmr.title"), true) {
            ui.add_space(6.0);
            self.timer_section(ui, p, &mut s);
            ui.add_space(8.0);
        }
        if section_header(ui, p, "ses-price", t("ses.prices"), true) {
            ui.add_space(6.0);
            row(ui, p, t("ses.tps"), |ui| ui.add(egui::DragValue::new(&mut s.audio_tokens_per_sec).range(1.0..=100.0)));
            row(ui, p, t("ses.price_in"), |ui| ui.add(egui::DragValue::new(&mut s.price_in_per_m).range(0.0..=100.0).speed(0.05).prefix("USD ")));
            row(ui, p, t("ses.price_out"), |ui| ui.add(egui::DragValue::new(&mut s.price_out_per_m).range(0.0..=200.0).speed(0.1).prefix("USD ")));
            let per_hour = 3600.0 * s.audio_tokens_per_sec * (s.price_in_per_m + s.price_out_per_m) / 1e6;
            hint(ui, p, &tf("ses.per_hour", &[&format!("{per_hour:.2}")]));
            ui.add_space(8.0);
        }
        *self.sh.settings.lock().unwrap() = s;
    }

    fn timer_section(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        let time_field = |ui: &mut egui::Ui, v: &mut String| {
            let ok = crate::schedule::parse_hhmm(v).is_some();
            let r = ui.add(egui::TextEdit::singleline(v).desired_width(64.0).font(mono(12.5)).hint_text("09:30")
                .text_color(if ok { p.text } else { p.err }));
            if !ok { r.on_hover_text(t("tmr.bad_time")); }
            ok
        };
        let view = self.sh.timer.lock().unwrap().clone();
        let now = chrono::Local::now().naive_local();
        // автозупинка
        row(ui, p, "", |ui| ui.checkbox(&mut s.timer_stop_enabled, t("tmr.stop")));
        if s.timer_stop_enabled {
            row(ui, p, t("tmr.mode"), |ui| {
                let o = [("after", t("tmr.mode_after").to_string()), ("at", t("tmr.mode_at").to_string())];
                segmented(ui, p, &mut s.timer_stop_mode, &o, None)
            });
            let ok = if s.timer_stop_mode == "at" {
                row(ui, p, t("tmr.at"), |ui| time_field(ui, &mut s.timer_stop_at))
            } else {
                row(ui, p, t("tmr.after"), |ui| {
                    ui.add(egui::DragValue::new(&mut s.timer_stop_after_min).range(1..=1440).speed(1.0).suffix(" min"));
                    let m = s.timer_stop_after_min;
                    ui.label(RichText::new(format!("= {}:{:02}", m / 60, m % 60)).font(mono(11.5)).color(p.text3));
                });
                true
            };
            if !ok {
                hint(ui, p, t("tmr.bad_time"));
            } else if let Some(d) = view.stop_at {
                hint(ui, p, &tf("tmr.stop_at", &[&d.format("%H:%M"), &crate::schedule::fmt_left((d - now).num_seconds())]));
            }
        }
        ui.add_space(4.0);
        // автозапуск
        row(ui, p, "", |ui| ui.checkbox(&mut s.timer_start_enabled, t("tmr.start")));
        if s.timer_start_enabled {
            let ok = row(ui, p, t("tmr.at"), |ui| time_field(ui, &mut s.timer_start_at));
            row(ui, p, t("tmr.repeat"), |ui| {
                let o = [("once", t("tmr.once").to_string()), ("daily", t("tmr.daily").to_string()),
                         ("weekdays", t("tmr.weekdays").to_string())];
                segmented(ui, p, &mut s.timer_start_repeat, &o, None)
            });
            if !ok {
                hint(ui, p, t("tmr.bad_time"));
            } else if let Some(d) = view.next_start {
                hint(ui, p, &tf("tmr.next_start", &[&d.format("%d.%m.%Y %H:%M")]));
            }
        }
        hint(ui, p, t("tmr.hint"));
    }

    // ---------------------------------------------------------------- діалог
    fn page_dialogue(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        if section_header(ui, p, "dlg-save", t("nav.dialogue"), true) {
            ui.add_space(6.0);
            row(ui, p, t("dlg.folder_label"), |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.output_dir).desired_width(ui.available_width() - 90.0));
                if button(ui, p, None, t("btn.choose"), 0, 0.0, 26.0).clicked() {
                    if let Some(f) = rfd::FileDialog::new().pick_folder() { s.output_dir = f.display().to_string(); }
                }
            });
            hint(ui, p, t("dlg.desc"));
            ui.add_space(6.0);
            let mut f: Vec<String> = s.export_formats.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
            for (code, label) in [("html", t("dlg.fmt_html")), ("md", "Markdown"), ("srt", "SRT"), ("csv", "CSV (Excel)")] {
                row(ui, p, if code == "html" { t("dlg.auto_formats") } else { "" }, |ui| {
                    let mut on = f.iter().any(|x| x == code);
                    if ui.checkbox(&mut on, label).changed() {
                        if on { f.push(code.into()) } else { f.retain(|x| x != code) }
                    }
                });
            }
            s.export_formats = f.join(",");
            ui.add_space(8.0);
        }
        if section_header(ui, p, "dlg-rec", t("dlg.rec"), true) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.record_output_wav, t("dlg.rec_out")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.record_input_wav, t("dlg.rec_in")));
            ui.add_space(8.0);
        }
        *self.sh.settings.lock().unwrap() = s;
        if section_header(ui, p, "dlg-actions", t("dlg.actions"), true) {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if button(ui, p, Some(Icon::Plus), t("dlg.new"), 0, 0.0, 28.0).clicked() { self.new_dialogue(); }
                if button(ui, p, Some(Icon::Export), t("dlg.save_as"), 0, 0.0, 28.0).clicked() { self.save_dialogue_as(); }
                if button(ui, p, Some(Icon::External), t("dlg.open_html"), 0, 0.0, 28.0).clicked() { self.open_html(); }
            });
        }
    }

    // ---------------------------------------------------------------- журнал
    fn page_log(&mut self, ui: &mut egui::Ui, p: &Pal) {
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if button(ui, p, Some(Icon::Export), t("log.report"), 1, 0.0, 28.0).clicked() { self.make_report(ui.ctx()); }
            if button(ui, p, Some(Icon::Folder), t("log.open_folder"), 0, 0.0, 28.0).clicked() { let _ = open::that(logging::logs_dir()); }
            if button(ui, p, None, t("log.copy"), 0, 0.0, 28.0).clicked() {
                let txt: Vec<String> = self.sh.live.lock().unwrap().logs.iter().cloned().collect();
                ui.ctx().copy_text(txt.join("\n"));
                self.sh.status(t("log.copied").into(), Level::Ok);
            }
            if button(ui, p, None, t("log.diag"), 0, 0.0, 28.0).clicked() {
                let mut l = self.sh.live.lock().unwrap();
                for line in logging::environment_report() { l.log(line); }
            }
        });
        {
            let mut s = self.sh.settings.lock().unwrap();
            if ui.checkbox(&mut s.verbose_log, t("log.verbose")).changed() { logging::set_verbose(s.verbose_log); }
        }
        ui.add_space(8.0);
        hrule(ui, p);
        let logs: Vec<String> = self.sh.live.lock().unwrap().logs.iter().cloned().collect();
        ui.add_space(6.0);
        for l in logs.iter().rev().take(400).rev() {
            ui.add(egui::Label::new(RichText::new(l).font(mono(11.5)).color(p.text2)).wrap());
        }
    }

    // ---------------------------------------------------------------- дії з діалогом
    fn new_dialogue(&mut self) {
        if self.sh.is_running() {
            self.sh.status(t("dlg.stop_first").into(), Level::Warn);
            return;
        }
        let (formats, root) = {
            let s = self.sh.settings.lock().unwrap();
            (s.export_formats.clone(), s.output_dir.clone())
        };
        {
            let mut d = self.sh.dialogue.lock().unwrap();
            d.export_all(&formats);
            *d = crate::transcript::DialogueStore::new(root);
        }
        self.sh.live.lock().unwrap().clear_text();
        self.sh.status(t("dlg.new_done").into(), Level::Ok);
    }

    fn save_dialogue_as(&mut self) {
        let (empty, name) = {
            let d = self.sh.dialogue.lock().unwrap();
            (d.is_empty(), d.folder.as_ref().and_then(|f| f.file_name()).map(|x| x.to_string_lossy().to_string()).unwrap_or("dialogue".into()))
        };
        if empty {
            self.sh.status(t("dlg.empty").into(), Level::Warn);
            return;
        }
        if let Some(f) = rfd::FileDialog::new().set_file_name(format!("{name}.html"))
            .add_filter("HTML", &["html"]).add_filter("Markdown", &["md"]).add_filter("Text", &["txt"])
            .add_filter("CSV", &["csv"]).add_filter("SRT", &["srt"]).save_file() {
            let r = self.sh.dialogue.lock().unwrap().export(&f);
            match r {
                Ok(path) => self.sh.status(tf("dlg.saved_to", &[&path.display()]), Level::Ok),
                Err(e) => self.sh.status(e.to_string(), Level::Error),
            }
        }
    }

    fn open_html(&mut self) {
        let r = {
            let d = self.sh.dialogue.lock().unwrap();
            if d.is_empty() { None } else { d.folder.clone().map(|f| d.export(&f.join("dialogue.html"))) }
        };
        match r {
            Some(Ok(path)) => { let _ = open::that(path); }
            Some(Err(e)) => self.sh.status(e.to_string(), Level::Error),
            None => self.sh.status(t("dlg.empty").into(), Level::Warn),
        }
    }

    fn make_report(&mut self, ctx: &egui::Context) {
        self.save();
        let s = self.sh.settings.lock().unwrap().clone();
        let keys = format!("gemini_api_key: {}, vertex_api_key: {}",
            if self.sh.secrets.get(GEMINI_KEY).is_empty() { "NOT set" } else { "set" },
            if self.sh.secrets.get(VERTEX_KEY).is_empty() { "NOT set" } else { "set" });
        let win: Vec<String> = self.sh.live.lock().unwrap().logs.iter().rev().take(200).rev().cloned().collect();
        let text = logging::redact(&format!(
            "=== {APP_NAME} {APP_VERSION} report, {} ===\n\n--- Environment ---\n{}\n\n--- Keys ---\n{keys}\n\n--- Settings ---\n{}\n\n--- Window log ---\n{}\n\n--- Log file {} (last 500 lines) ---\n{}",
            chrono::Local::now().format("%d.%m.%Y %H:%M:%S"), logging::environment_report().join("\n"),
            serde_json::to_string_pretty(&s).unwrap_or_default(), win.join("\n"), logging::log_file().display(), logging::tail(500)));
        let path = logging::logs_dir().join(format!("report_{}.txt", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
        let _ = std::fs::write(&path, &text);
        ctx.copy_text(text);
        self.sh.status(tf("log.report_done", &[&path.display()]), Level::Ok);
        let _ = open::that(logging::logs_dir());
    }
}

fn test_tone(sh: &Arc<Shared>, device: String) {
    let sh = sh.clone();
    std::thread::spawn(move || match audio::play_test_tone(if device == DEV_SAME || device == DEV_NONE { String::new() } else { device }) {
        Ok(name) => sh.status(tf("aud.tone_ok", &[&name]), Level::Ok),
        Err(e) => sh.status(e, Level::Error),
    });
}

fn test_connection(sh: &Arc<Shared>, s: Settings) {
    sh.status(t("conn.testing").into(), Level::Info);
    let sh = sh.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
        let secrets = sh.secrets.clone();
        let s2 = s.clone();
        let ep: gemini::EndpointFn = Arc::new(move || gemini::build_endpoint(&s2, &secrets));
        let res = match rt {
            Ok(rt) => rt.block_on(gemini::test_connection(s, ep)),
            Err(e) => Err(e.to_string()),
        };
        match res {
            Ok(m) => sh.status(tf("conn.test_ok", &[&m]), Level::Ok),
            Err(e) => {
                log::error!("Перевірка з'єднання: {e}");
                sh.status(tf("conn.test_fail", &[&e.chars().take(300).collect::<String>()]), Level::Error)
            }
        }
    });
}

fn gcloud_login(sh: &Arc<Shared>, project: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let found = std::process::Command::new("cmd").args(["/C", "where", "gcloud"]).creation_flags(0x08000000)
            .output().map(|o| o.status.success()).unwrap_or(false);
        if !found {
            sh.status(t("conn.no_gcloud").into(), Level::Warn);
            let _ = open::that("https://cloud.google.com/sdk/docs/install");
            return;
        }
        let mut cmd = "gcloud auth application-default login".to_string();
        if !project.trim().is_empty() {
            cmd += &format!(" && gcloud auth application-default set-quota-project {}", project.trim());
        }
        let _ = std::process::Command::new("cmd").args(["/C", "start", "gcloud", "cmd", "/K", &cmd]).spawn();
        sh.status(t("conn.gcloud_started").into(), Level::Ok);
    }
    #[cfg(not(windows))]
    {
        let _ = project;
        match std::process::Command::new("gcloud").args(["auth", "application-default", "login"]).spawn() {
            Ok(_) => sh.status(t("conn.gcloud_started").into(), Level::Ok),
            Err(_) => {
                sh.status(t("conn.no_gcloud").into(), Level::Warn);
                let _ = open::that("https://cloud.google.com/sdk/docs/install");
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let (dark, overlay_on, panel_on, speak_on, lang) = {
            let s = self.sh.settings.lock().unwrap();
            (s.dark_theme, s.overlay_enabled, s.floating_enabled, s.spk_floating, s.ui_lang.clone())
        };
        set_lang(i18n::lang_from_code(&lang));
        overlay::guard_stray_windows(ctx, overlay_on, panel_on, speak_on);
        let p = Pal::new(dark);
        self.apply_theme(ctx, &p);
        self.hotkeys(ctx);
        self.poll_meeting();
        {
            let s = self.sh.settings.lock().unwrap().clone();
            self.sh.sync_subtitles(&s);
        }
        egui::TopBottomPanel::top("toolbar").exact_height(54.0)
            .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(12, 0)))
            .show(ctx, |ui| self.toolbar(ui, &p));
        egui::TopBottomPanel::bottom("status").exact_height(26.0)
            .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(10, 0)))
            .show(ctx, |ui| self.status_bar(ui, &p));
        egui::SidePanel::right("rail").exact_width(44.0).resizable(false)
            .frame(egui::Frame::new().fill(p.panel))
            .show(ctx, |ui| self.rail(ui, &p));
        if let Some(page) = self.insp {
            egui::SidePanel::right("inspector").default_width(420.0).width_range(360.0..=680.0).resizable(true)
                .frame(egui::Frame::new().fill(p.panel))
                .show(ctx, |ui| self.inspector(ui, &p, page));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.app))
            .show(ctx, |ui| self.transcript(ui, &p));
        if overlay_on {
            overlay::show_overlay(ctx, self.sh.clone(), self.fonts.clone());
        }
        if panel_on {
            overlay::show_panel(ctx, self.sh.clone());
        }
        if speak_on {
            speak_widget::show_speak_widget(ctx, self.sh.clone());
        }
        if self.sh.is_running() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.sh.stop();
        let t0 = std::time::Instant::now();
        while self.sh.is_running() && t0.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let formats = self.sh.settings.lock().unwrap().export_formats.clone();
        self.sh.dialogue.lock().unwrap().export_all(&formats);
        self.save();
        log::info!("Вихід");
    }
}

impl App {
    /// Вміст спливного мікшера на панелі вгорі.
    fn mixer(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        let before = (s.output_volume, s.sys_duck_level, s.pass_voice, s.pass_bg, s.sys_duck_mode.clone());
        ui.label(RichText::new(t("mix.title")).font(semibold(14.0)).color(p.text));
        ui.add_space(4.0);
        egui::Grid::new("mixer-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(t("mix.translation"));
            ui.horizontal(|ui| pct_slider(ui, p, &mut s.output_volume, 0.0, 1.5));
            ui.end_row();
            match s.input_kind.as_str() {
                "system" => {
                    ui.label(t("mix.others"));
                    ui.horizontal(|ui| {
                        let o = [("off", t("sys.duck_off").to_string()), ("speech", t("sys.duck_speech").to_string()),
                                 ("always", t("sys.duck_always").to_string())];
                        segmented(ui, p, &mut s.sys_duck_mode, &o, None)
                    });
                    ui.end_row();
                    if s.sys_duck_mode != "off" {
                        ui.label(t("sys.level"));
                        ui.horizontal(|ui| pct_slider(ui, p, &mut s.sys_duck_level, crate::winmix::MIN_DUCK, 1.0));
                        ui.end_row();
                    }
                }
                _ if s.pass_enabled => {
                    ui.label(t("pass.voice"));
                    ui.horizontal(|ui| pct_slider(ui, p, &mut s.pass_voice, 0.0, 1.0));
                    ui.end_row();
                    ui.label(t("pass.bg"));
                    ui.horizontal(|ui| pct_slider(ui, p, &mut s.pass_bg, 0.0, 1.5));
                    ui.end_row();
                }
                _ => {}
            }
        });
        match s.input_kind.as_str() {
            "system" => {
                if let Some((progs, applied)) = crate::winmix::current() {
                    hint(ui, p, &tf("sys.now", &[&format!("{:.0}", applied * 100.0), &if progs.is_empty() { "—".to_string() } else { progs.join(", ") }]));
                }
                if s.sys_duck_mode != before.4 && self.sh.is_running() {
                    hint(ui, p, t("mix.restart"));
                }
            }
            _ if s.pass_enabled => {}
            _ => hint(ui, p, t("mix.no_original")),
        }
        if (s.output_volume, s.sys_duck_level, s.pass_voice, s.pass_bg, s.sys_duck_mode.clone()) != before {
            *self.sh.ctrl.volumes.lock().unwrap() = crate::controller::Volumes::from(&s);
            let mut g = self.sh.settings.lock().unwrap();
            g.output_volume = s.output_volume;
            g.sys_duck_level = s.sys_duck_level;
            g.sys_duck_mode = s.sys_duck_mode.clone();
            g.pass_voice = s.pass_voice;
            g.pass_bg = s.pass_bg;
        }
    }
}

/// Повзунок у відсотках із децибелами поруч.
fn pct_slider(ui: &mut egui::Ui, p: &Pal, v: &mut f32, min: f32, max: f32) -> egui::Response {
    let r = ui.add(egui::Slider::new(v, min..=max).show_value(false));
    let db = 20.0 * v.max(1e-3).log10();
    let txt = if *v <= 1e-3 { "0%".to_string() } else { format!("{:.0}% · {db:+.0} dB", *v * 100.0) };
    ui.label(RichText::new(txt).font(mono(11.5)).color(p.text3));
    r
}

// ================================================================ безпека ключів
impl App {
    /// Де зберігається ключ, перевірка, режим «лише на сеанс», видалення й поради з обмеження ключа.
    fn key_security(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut crate::config::Settings) {
        use crate::secrets::Store;
        ui.add_space(4.0);
        let key = self.gemini_key.trim().to_string();
        let stored = self.sh.secrets.get(GEMINI_KEY);
        let store = if key.is_empty() { Store::None } else if key != stored { Store::None } else { self.sh.secrets.store(GEMINI_KEY) };
        let place = match store {
            Store::Keyring => t("sec.st_keyring"),
            Store::Encrypted => t("sec.st_encrypted"),
            Store::PlainFile => t("sec.st_plain"),
            Store::Env => t("sec.st_env"),
            Store::Session => t("sec.st_session"),
            Store::None => if key.is_empty() { t("sec.st_none") } else { t("sec.st_unsaved") },
        };
        let colour = match store { Store::PlainFile => p.warn, Store::None if key.is_empty() => p.text3, _ => p.text2 };
        row(ui, p, t("sec.status"), |ui| {
            if !key.is_empty() {
                ui.label(RichText::new(crate::secrets::fingerprint(&key)).font(mono(12.0)).color(p.text));
            }
            ui.label(RichText::new(place).font(ui_font(12.0)).color(colour));
        });
        if !key.is_empty() && !crate::secrets::looks_like_key(&key) {
            hint(ui, p, t("sec.bad_format"));
        }
        row(ui, p, "", |ui| ui.checkbox(&mut s.key_session_only, t("sec.session_only")));
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!key.is_empty(), egui::Button::new(t("sec.check"))).clicked() {
                let (k, out) = (key.clone(), self.key_check.clone());
                *out.lock().unwrap() = Some(t("sec.checking").into());
                std::thread::spawn(move || {
                    let r = crate::genai::Client::new(&k).check_key();
                    *out.lock().unwrap() = Some(match r {
                        Ok(n) => tf("sec.check_ok", &[&n]),
                        Err(e) => tf("sec.check_fail", &[&e]),
                    });
                });
            }
            if ui.add_enabled(!key.is_empty() || store != Store::None, egui::Button::new(t("sec.forget"))).clicked() {
                self.sh.secrets.forget(GEMINI_KEY);
                self.gemini_key.clear();
                *self.key_check.lock().unwrap() = Some(t("sec.forgotten").into());
            }
            if button(ui, p, Some(Icon::External), t("sec.restrict"), 0, 0.0, 24.0).clicked() {
                let _ = open::that("https://console.cloud.google.com/apis/credentials");
            }
            if button(ui, p, Some(Icon::External), t("sec.budget"), 0, 0.0, 24.0).clicked() {
                let _ = open::that("https://console.cloud.google.com/billing/budgets");
            }
        });
        if let Some(m) = self.key_check.lock().unwrap().clone() {
            hint(ui, p, &m);
        }
        hint(ui, p, t("sec.hint"));
    }
}
