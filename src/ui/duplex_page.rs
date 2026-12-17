//! Сторінка «Розмова»: Gemini Live Duplex, повнодуплексна голосова розмова з налаштуваннями.

use super::widgets::*;
use super::App;
use crate::duplex::{self, Event};
use crate::i18n::{t, tf};
use egui::RichText;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

/// Стан розмови для відображення.
#[derive(Default)]
pub struct DxState {
    pub status: String,
    pub error: Option<String>,
    /// (джерело, текст, завершено)
    pub lines: Vec<(String, String, bool)>,
    pub running: bool,
}

pub type DxShared = Arc<Mutex<DxState>>;

const LANGS: &[(&str, &str)] = &[("en-US", "English (US)"), ("en-GB", "English (UK)"), ("uk-UA", "Українська"), ("pl-PL", "Polski"),
                                 ("de-DE", "Deutsch"), ("fr-FR", "Français"), ("es-ES", "Español")];

fn on_event(st: DxShared) -> duplex::OnEvent {
    let open: Arc<Mutex<std::collections::HashMap<String, usize>>> = Arc::default();
    Arc::new(move |e: Event| {
        let mut g = st.lock().unwrap();
        match e {
            Event::Status(s) => g.status = s,
            Event::Idle => g.status = "idle".into(),
            Event::Error(m) => g.error = Some(m),
            Event::Ended => { g.running = false; if g.status != "ended" { g.status = "ended".into(); } }
            Event::Transcript { id, source, text, done } => {
                let mut o = open.lock().unwrap();
                match o.get(&id).copied() {
                    Some(i) if i < g.lines.len() => {
                        g.lines[i].1.push_str(&text);
                        if done { g.lines[i].2 = true; o.remove(&id); }
                    }
                    _ if !text.is_empty() => {
                        g.lines.push((source, text, done));
                        if !done { o.insert(id, g.lines.len() - 1); }
                        if g.lines.len() > 400 { g.lines.drain(..100); o.clear(); }
                    }
                    _ => {}
                }
            }
        }
    })
}

impl App {
    pub(super) fn page_duplex(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        let running = self.dx.lock().unwrap().running;
        if running {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        if section_header(ui, p, "dx-main", "Gemini Live Duplex", true) {
            ui.add_space(6.0);
            hint(ui, p, t("dx.desc"));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if !running {
                    if button(ui, p, Some(Icon::Play), t("dx.start"), 1, 0.0, 30.0).clicked() {
                        self.dx_start(&s);
                    }
                } else {
                    if button(ui, p, Some(Icon::Stop), t("dx.stop"), 0, 0.0, 30.0).clicked() {
                        if let Some(mut sess) = self.dx_session.take() {
                            std::thread::spawn(move || sess.stop());
                        }
                    }
                    let muted = self.dx_session.as_ref().is_some_and(|x| x.muted.load(Ordering::Relaxed));
                    if button(ui, p, Some(if muted { Icon::MicOff } else { Icon::Mic }), t(if muted { "dx.unmute" } else { "dx.mute" }), 0, 0.0, 30.0).clicked() {
                        if let Some(x) = &self.dx_session {
                            x.muted.store(!muted, Ordering::Relaxed);
                        }
                    }
                }
                let st = self.dx.lock().unwrap();
                let label = match st.status.as_str() {
                    "" => String::new(),
                    "creating" | "connecting" => t("dx.st_connecting").to_string(),
                    "reconnecting" => t("dx.st_reconnecting").to_string(),
                    "live" | "in_progress" => t("dx.st_live").to_string(),
                    "idle" => t("dx.st_idle").to_string(),
                    "ended" => t("dx.st_ended").to_string(),
                    o => o.to_string(),
                };
                ui.label(RichText::new(label).font(ui_font(12.5)).color(if running { p.accent } else { p.text2 }));
            });
            if let Some(e) = self.dx.lock().unwrap().error.clone() {
                ui.add(egui::Label::new(RichText::new(e).font(ui_font(12.0)).color(p.err)).wrap());
            }
            // розмова
            let lines = self.dx.lock().unwrap().lines.clone();
            if !lines.is_empty() {
                ui.add_space(6.0);
                egui::Frame::new().fill(p.raised).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical().id_salt("dx-lines").max_height(260.0).stick_to_bottom(true).show(ui, |ui| {
                        for (src, text, _) in &lines {
                            let who = if src == "user" { t("dx.you") } else { "Gemini" };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(format!("{who}:")).font(semibold(12.0)).color(if src == "user" { p.text2 } else { p.accent }));
                                ui.label(RichText::new(text).font(ui_font(12.5)).color(p.text));
                            });
                        }
                    });
                });
                ui.horizontal(|ui| {
                    if ui.button(t("dx.copy")).clicked() {
                        let txt: String = lines.iter().map(|(s, t_, _)| format!("{}: {t_}\n", if s == "user" { t("dx.you") } else { "Gemini" })).collect();
                        ui.ctx().copy_text(txt);
                    }
                    if ui.button(t("dx.clear")).clicked() {
                        self.dx.lock().unwrap().lines.clear();
                    }
                });
            }
            ui.add_space(8.0);
        }
        ui.add_enabled_ui(!running, |ui| {
            if section_header(ui, p, "dx-set", t("dx.h_settings"), true) {
                ui.add_space(6.0);
                let roles = [("assistant", t("dx.role_assistant").to_string()), ("interpreter", t("dx.role_interpreter").to_string()),
                             ("custom", t("dx.role_custom").to_string())];
                row(ui, p, t("dx.role"), |ui| segmented(ui, p, &mut s.dx_role, &roles, None));
                hint(ui, p, match s.dx_role.as_str() {
                    "interpreter" => t("dx.role_interpreter_hint"),
                    "custom" => t("dx.role_custom_hint"),
                    _ => t("dx.role_assistant_hint"),
                });
                row(ui, p, if s.dx_role == "custom" { t("dx.instruction") } else { t("dx.instruction_extra") }, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut s.dx_instruction).desired_rows(3).desired_width(ui.available_width()));
                });
                row(ui, p, "", |ui| ui.checkbox(&mut s.dx_use_profile, t("dx.use_profile")));
                ui.add_space(4.0);
                row(ui, p, t("dx.model"), |ui| super::transcribe_page::model_combo(ui, p, "dx-model", &mut s.dx_model, "live_duplex"));
                row(ui, p, t("trn.voice"), |ui| ui.add(egui::TextEdit::singleline(&mut s.dx_voice).hint_text(duplex::DEFAULT_VOICE).desired_width(160.0)));
                hint(ui, p, t("dx.voice_hint"));
                row(ui, p, t("dx.language"), |ui| {
                    let shown = LANGS.iter().find(|(c, _)| *c == s.dx_language).map(|(c, n)| format!("{n} ({c})")).unwrap_or_else(|| s.dx_language.clone());
                    egui::ComboBox::from_id_salt("dx-lang").width(200.0).selected_text(shown).show_ui(ui, |ui| {
                        ui.add(egui::TextEdit::singleline(&mut s.dx_language).hint_text("BCP-47").desired_width(180.0));
                        for (c, n) in LANGS {
                            ui.selectable_value(&mut s.dx_language, c.to_string(), format!("{n} ({c})"));
                        }
                    });
                });
                if !s.dx_language.starts_with("en") {
                    ui.label(RichText::new(t("dx.lang_warn")).font(ui_font(11.5)).color(p.warn));
                }
                let levels = [("low", t("dx.low").to_string()), ("medium", t("dx.medium").to_string()), ("high", t("dx.high").to_string())];
                row(ui, p, t("dx.thinking"), |ui| segmented(ui, p, &mut s.dx_thinking, &levels, None));
                hint(ui, p, t("dx.thinking_hint"));
                let lh = [("low", "LOW".to_string()), ("high", "HIGH".to_string())];
                row(ui, p, t("dx.backchannel"), |ui| segmented(ui, p, &mut s.dx_backchannel, &lh, None));
                row(ui, p, t("dx.interruption"), |ui| segmented(ui, p, &mut s.dx_interruption, &lh, None));
                hint(ui, p, t("dx.soft_hint"));
                row(ui, p, "", |ui| ui.checkbox(&mut s.dx_search, t("dx.search")));
                ui.add_space(4.0);
                let ins = crate::audio::list_input_devices();
                let outs = crate::audio::list_output_devices();
                row(ui, p, t("dx.input"), |ui| {
                    egui::ComboBox::from_id_salt("dx-in").width(240.0).selected_text(if s.dx_input.is_empty() { t("dx.default").to_string() } else { s.dx_input.clone() })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut s.dx_input, String::new(), t("dx.default"));
                            for d in &ins { ui.selectable_value(&mut s.dx_input, d.clone(), d); }
                        });
                });
                row(ui, p, t("dx.output"), |ui| {
                    egui::ComboBox::from_id_salt("dx-out").width(240.0).selected_text(if s.dx_output.is_empty() { t("dx.default").to_string() } else { s.dx_output.clone() })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut s.dx_output, String::new(), t("dx.default"));
                            for d in &outs { ui.selectable_value(&mut s.dx_output, d.clone(), d); }
                        });
                });
                row(ui, p, t("dx.volume"), |ui| ui.add(egui::Slider::new(&mut s.dx_volume, 0.0..=2.0).fixed_decimals(2)));
                hint(ui, p, t("dx.devices_hint"));
                ui.add_space(8.0);
            }
        });
        *self.sh.settings.lock().unwrap() = s;
    }

    fn dx_start(&mut self, s: &crate::config::Settings) {
        let key = self.sh.secrets.get(crate::secrets::GEMINI_KEY);
        let (model, note) = crate::catalog::resolve(s.dx_model.trim());
        let context = if s.dx_use_profile {
            crate::transcribe::ProfileRef {
                left: s.source_lang.clone(), right: s.target_lang.clone(),
                instr_fwd: if s.instructions_enabled { s.instructions_text.clone() } else { String::new() },
                instr_rev: if s.instructions_enabled { s.instructions_text_rev.clone() } else { String::new() },
                glossary_text: s.glossary_text.clone(), glossary_file: s.glossary_file.clone(),
            }.instruction(&s.source_lang, &s.target_lang)
        } else {
            String::new()
        };
        let o = duplex::Opts {
            model, voice: s.dx_voice.clone(), language: s.dx_language.clone(), thinking: s.dx_thinking.clone(),
            backchannel: s.dx_backchannel.clone(), interruption: s.dx_interruption.clone(), search: s.dx_search, role: s.dx_role.clone(),
            instruction: s.dx_instruction.clone(), context, source_lang: s.source_lang.clone(), target_lang: s.target_lang.clone(),
        };
        {
            let mut g = self.dx.lock().unwrap();
            g.error = note;
            g.status = "connecting".into();
            g.running = true;
        }
        match duplex::Session::start(o, key, s.dx_input.clone(), s.dx_output.clone(), s.dx_volume, duplex::REST_BASE.into(),
                                     duplex::WS_URL.into(), on_event(self.dx.clone())) {
            Ok(sess) => self.dx_session = Some(sess),
            Err(e) => {
                let mut g = self.dx.lock().unwrap();
                g.error = Some(tf("dx.start_failed", &[&e]));
                g.running = false;
                g.status.clear();
            }
        }
    }
}
