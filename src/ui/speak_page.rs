//! Сторінка «Написати й озвучити»: для спікера, який зараз не може говорити.

use super::widgets::*;
use super::App;
use crate::config::{Settings, DEV_DEFAULT, DEV_NONE, DEV_SAME};
use crate::i18n::{t, tf};
use crate::speak::State;
use eframe::egui::{self, RichText};

impl App {
    pub(super) fn page_speak(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        {
            let ctx = ui.ctx().clone();
            self.sh.speaker.set_on_change(Box::new(move || ctx.request_repaint()));
        }
        hint(ui, p, t("spk.intro"));
        ui.add_space(6.0);

        // ---------- текст
        let id = egui::Id::new("spk-text");
        let mut text: String = ui.data_mut(|d| d.get_temp(id).unwrap_or_default());
        let r = ui.add(egui::TextEdit::multiline(&mut text).hint_text(t("spk.placeholder")).desired_rows(5)
            .desired_width(f32::INFINITY).font(egui::FontId::proportional(16.0)));
        let send_keys = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
        ui.add_space(4.0);
        let mut say: Option<String> = None;
        ui.horizontal(|ui| {
            if button(ui, p, Some(Icon::Speaker), t("spk.say"), 1, 0.0, 32.0).on_hover_text("Ctrl+Enter").clicked() || send_keys {
                say = Some(text.trim().to_string());
            }
            if button(ui, p, Some(Icon::Stop), t("spk.stop"), 0, 0.0, 32.0).clicked() {
                self.sh.speaker.stop();
            }
            if self.sh.speaker.busy() {
                ui.spinner();
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
        });

        // ---------- швидкі фрази
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let mut remove = None;
            for (i, q) in s.spk_quick.iter().enumerate() {
                let r = ui.button(q).on_hover_text(t("spk.quick_tip"));
                if r.clicked() { say = Some(q.clone()); }
                if r.secondary_clicked() { remove = Some(i); }
            }
            if let Some(i) = remove { s.spk_quick.remove(i); }
            if !text.trim().is_empty() && ui.small_button(t("spk.quick_add")).clicked() && !s.spk_quick.contains(&text.trim().to_string()) {
                s.spk_quick.push(text.trim().to_string());
            }
        });

        if let Some(txt) = say.filter(|x| !x.is_empty()) {
            match self.speak_opts(&s) {
                Ok(o) => {
                    let n = self.sh.speaker.say(&txt, o);
                    self.sh.status(tf("spk.queued", &[&n]), crate::gemini::Level::Ok);
                    if Some(&txt) == Some(&text.trim().to_string()) { text.clear(); }
                }
                Err(e) => self.sh.status(e, crate::gemini::Level::Warn),
            }
        }
        ui.data_mut(|d| d.insert_temp(id, text));

        // ---------- налаштування
        ui.add_space(8.0);
        if section_header(ui, p, "spk-opts", t("spk.opts"), true) {
            ui.add_space(6.0);
            row(ui, p, t("spk.where"), |ui| {
                ui.checkbox(&mut s.spk_vmic, t("spk.vmic"));
                ui.checkbox(&mut s.spk_headphones, t("spk.headphones"));
            });
            row(ui, p, "", |ui| ui.checkbox(&mut s.spk_translate, t("spk.translate")));
            if s.spk_translate {
                row(ui, p, t("spk.lang"), |ui| {
                    if s.spk_lang.is_empty() { s.spk_lang = s.source_lang.clone(); }
                    super::lang_combo(ui, "spk-lang", &mut s.spk_lang)
                });
            }
            row(ui, p, t("spk.voice"), |ui| {
                egui::ComboBox::from_id_salt("spk-voice").width(200.0).height(380.0).selected_text(&s.spk_voice).show_ui(ui, |ui| {
                    for v in crate::catalog::voices() { ui.selectable_value(&mut s.spk_voice, v.clone(), v); }
                });
            });
            row(ui, p, t("spk.style"), |ui| ui.add(egui::TextEdit::singleline(&mut s.spk_style).hint_text(t("spk.style_hint")).desired_width(ui.available_width())));
            row(ui, p, t("spk.volume"), |ui| ui.add(egui::Slider::new(&mut s.spk_volume, 0.1..=1.5).show_value(false)));
            hint(ui, p, t("spk.hint"));
            ui.add_space(8.0);
        }

        // ---------- черга й історія
        let blocks = self.sh.speaker.blocks.lock().unwrap().clone();
        if !blocks.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t("spk.history")).font(semibold(12.5)).color(p.text2));
                if ui.small_button(t("spk.clear")).clicked() { self.sh.speaker.clear_history(); }
            });
            egui::ScrollArea::vertical().max_height(320.0).stick_to_bottom(true).show(ui, |ui| {
                for b in &blocks {
                    let (label, col) = match &b.state {
                        State::Queued => (t("spk.st_queued").to_string(), p.text3),
                        State::Translating => (t("spk.st_translating").to_string(), p.accent),
                        State::Synth => (t("spk.st_synth").to_string(), p.accent),
                        State::Playing => (t("spk.st_playing").to_string(), p.ok),
                        State::Done => (t("spk.st_done").to_string(), p.text3),
                        State::Cancelled => (t("spk.st_cancelled").to_string(), p.text3),
                        State::Failed(e) => (tf("spk.st_failed", &[e]), p.err),
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(label).font(mono(11.0)).color(col));
                        ui.label(RichText::new(&b.text).color(p.text));
                        if !b.spoken.is_empty() && b.spoken != b.text {
                            ui.label(RichText::new(format!("→ {}", b.spoken)).color(p.text2));
                        }
                    });
                }
            });
        }
        *self.sh.settings.lock().unwrap() = s;
    }

    /// Знімок налаштувань для черги: ключ, пристрої, голос, переклад.
    fn speak_opts(&self, s: &Settings) -> Result<crate::speak::Opts, String> {
        let key = self.sh.secrets.get(crate::secrets::GEMINI_KEY);
        if key.trim().is_empty() {
            return Err(t("spk.need_key").into());
        }
        let mut devices = vec![];
        if s.spk_vmic {
            let outs = crate::audio::list_output_devices();
            let dev = if s.vmic_device.trim().is_empty() { crate::audio::find_virtual_cable(&outs) } else { Some(s.vmic_device.clone()) };
            match dev {
                Some(d) => devices.push(d),
                None => return Err(t("vmic.no_cable").into()),
            }
        }
        if s.spk_headphones {
            let d = if s.output_device == DEV_NONE || s.output_device == DEV_SAME { DEV_DEFAULT.to_string() } else { s.output_device.clone() };
            if !devices.contains(&d) { devices.push(d); }
        }
        if devices.is_empty() {
            return Err(t("spk.no_target").into());
        }
        let lang = if s.spk_lang.is_empty() { s.source_lang.clone() } else { s.spk_lang.clone() };
        Ok(crate::speak::Opts {
            key,
            tts_model: s.trn_tts_model.clone(),
            voice: if s.spk_voice.trim().is_empty() { "Kore".into() } else { s.spk_voice.clone() },
            style: s.spk_style.clone(),
            translate_to: s.spk_translate.then_some(lang),
            text_model: s.trn_text_model.clone(),
            devices,
            volume: s.spk_volume,
        })
    }
}
