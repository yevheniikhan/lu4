//! Сторінка «Транскрипція»: файл, посилання або діалог → текст → вичитка → підсумки.

use super::overlay::fmt_hms;
use super::widgets::*;
use super::App;
use crate::config::Settings;
use crate::i18n::{t, tf};
use crate::tools::{self, Tool};
use crate::transcribe::{JobSpec, Source};
use egui::RichText;
use std::sync::atomic::Ordering;


const MEDIA_EXT: &[&str] = &["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "wma", "amr", "webm", "mp4", "mkv", "mov",
                             "avi", "wmv", "m4v", "mpg", "mpeg", "3gp", "ts", "mts"];

impl App {
    pub(super) fn page_transcribe(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        let running = self.trn_job.state.lock().unwrap().running;
        if running {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
        self.trn_live(ui, p, running);
        self.trn_meeting(ui, p, &mut s, running);
        self.trn_captions(ui, p, &mut s);
        ui.add_enabled_ui(!running, |ui| {
            self.trn_source(ui, p, &mut s);
            self.trn_scenario(ui, p, &mut s);
            if s.trn_source != "dialogue" {
                self.trn_step_models(ui, p, &mut s);
            }
            self.trn_options(ui, p, &mut s);
            self.trn_dub(ui, p, &mut s);
            self.trn_glossary(ui, p, &mut s);
            self.trn_tools(ui, p);
            self.trn_whisper(ui, p, &mut s);
            self.trn_maintenance(ui, p);
        });
        *self.sh.settings.lock().unwrap() = s.clone();
        self.trn_run(ui, p, &s, running);
    }

    fn trn_source(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        if !section_header(ui, p, "trn-src", t("trn.h_source"), true) {
            return;
        }
        ui.add_space(6.0);
        let opts = [("file", t("trn.src_file").to_string()), ("url", t("trn.src_url").to_string()), ("dialogue", t("trn.src_dialogue").to_string())];
        row(ui, p, "", |ui| segmented(ui, p, &mut s.trn_source, &opts, None));
        match s.trn_source.as_str() {
            "url" => {
                row(ui, p, "URL", |ui| ui.add(egui::TextEdit::singleline(&mut s.trn_url).hint_text("https://www.youtube.com/watch?v=…")
                    .desired_width(ui.available_width())));
                hint(ui, p, t("trn.url_hint"));
            }
            "dialogue" => hint(ui, p, t("trn.dialogue_hint")),
            _ => {
                row(ui, p, t("trn.file"), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut s.trn_file).desired_width(ui.available_width() - 90.0));
                    if button(ui, p, None, t("btn.choose"), 0, 0.0, 26.0).clicked() {
                        if let Some(f) = rfd::FileDialog::new().add_filter(t("trn.media_filter"), MEDIA_EXT).pick_file() {
                            s.trn_file = f.display().to_string();
                        }
                    }
                });
                hint(ui, p, t("trn.file_hint"));
            }
        }
        ui.add_space(8.0);
    }

    fn trn_options(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        if s.trn_source != "dialogue" && section_header(ui, p, "trn-asr", t("trn.h_asr"), true) {
            ui.add_space(6.0);
            let engines = [("gemini", "Gemini".to_string()), ("whisper", t("whisper.engine").to_string())];
            row(ui, p, t("whisper.engine_lbl"), |ui| segmented(ui, p, &mut s.trn_engine, &engines, None));
            if s.trn_engine == "whisper" {
                let inst = crate::whisper::installed();
                if inst.is_empty() {
                    hint(ui, p, t("whisper.none_installed"));
                } else {
                    if !inst.iter().any(|m| m.name == s.trn_whisper_model) {
                        s.trn_whisper_model = inst[0].name.clone();
                    }
                    row(ui, p, t("whisper.model"), |ui| {
                        egui::ComboBox::from_id_salt("wh-model").selected_text(s.trn_whisper_model.clone()).show_ui(ui, |ui| {
                            for m in &inst {
                                ui.selectable_value(&mut s.trn_whisper_model, m.name.clone(),
                                                    format!("{}  ({:.0} MB)", m.name, m.size as f64 / 1e6));
                            }
                        });
                    });
                }
                hint(ui, p, if crate::whisper::AVAILABLE { t("whisper.engine_hint") } else { t("whisper.unavailable") });
            }
            let langs = [("auto", t("trn.lang_auto").to_string()), ("uk", "UK".to_string()), ("en", "EN".to_string()), ("uk,en", "UK + EN".to_string())];
            row(ui, p, t("trn.lang"), |ui| segmented(ui, p, &mut s.trn_language, &langs, None));
            if s.trn_engine != "whisper" {
                row(ui, p, "", |ui| ui.checkbox(&mut s.trn_timestamps, t("trn.timestamps")));
                row(ui, p, "", |ui| ui.checkbox(&mut s.trn_diarization, t("trn.diarization")));
                row(ui, p, "", |ui| ui.add_enabled(!s.trn_timestamps && !s.trn_diarization, egui::Checkbox::new(&mut s.trn_smart, t("trn.smart"))));
            }
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_use_glossary, t("trn.use_glossary")));
            if s.trn_engine != "whisper" {
                hint(ui, p, t("trn.asr_hint"));
            }
            ui.add_space(8.0);
        }
        if section_header(ui, p, "trn-ai", t("trn.h_ai"), true) {
            ui.add_space(6.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_proofread, t("trn.proofread")));
            row(ui, p, "", |ui| ui.add_enabled(s.trn_proofread, egui::Checkbox::new(&mut s.trn_search, t("trn.search"))));
            hint(ui, p, t("trn.proofread_hint"));
            ui.label(RichText::new(t("trn.context")).font(ui_font(12.5)).color(p.text2));
            ui.add(egui::TextEdit::multiline(&mut s.trn_context).hint_text(t("trn.context_hint")).desired_rows(3).desired_width(ui.available_width()));
            ui.add_space(4.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_summary_short, t("trn.sum_short_opt")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_summary_detailed, t("trn.sum_detailed_opt")));
            let sl = [("uk", "UK".to_string()), ("en", "EN".to_string()), ("auto", t("trn.as_recording").to_string())];
            row(ui, p, t("trn.sum_lang"), |ui| segmented(ui, p, &mut s.trn_summary_lang, &sl, None));
            let pdf = [("auto", t("trn.pdf_auto").to_string()), ("latex", "LaTeX".to_string()), ("browser", "Edge".to_string()), ("none", t("trn.pdf_none").to_string())];
            row(ui, p, "PDF", |ui| segmented(ui, p, &mut s.trn_pdf_engine, &pdf, None));
            let latex = crate::report::find_latex().map(|p| p.display().to_string());
            let browser = crate::report::find_browser().is_some();
            hint(ui, p, &tf("trn.pdf_hint", &[&latex.unwrap_or_else(|| t("trn.not_found").into()), &if browser { t("trn.found") } else { t("trn.not_found") }]));
            row(ui, p, t("trn.model"), |ui| {
                model_combo(ui, p, "trn-model", &mut s.trn_text_model, "text");
            });
            let th = [("low", t("trn.think_low").to_string()), ("medium", t("trn.think_medium").to_string()), ("high", t("trn.think_high").to_string())];
            row(ui, p, t("trn.thinking"), |ui| segmented(ui, p, &mut s.trn_thinking, &th, None));
            hint(ui, p, t("trn.model_hint"));
            if s.trn_source != "dialogue" {
                row(ui, p, "", |ui| ui.checkbox(&mut s.trn_keep_audio, t("trn.keep_audio")));
            }
            ui.add_space(8.0);
        }
    }

    fn trn_dub(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        if !section_header(ui, p, "trn-dub", t("trn.h_dub"), true) {
            return;
        }
        ui.add_space(6.0);
        row(ui, p, "", |ui| ui.checkbox(&mut s.trn_translate, t("trn.translate")));
        let media = s.trn_source != "dialogue";
        row(ui, p, "", |ui| ui.add_enabled(media, egui::Checkbox::new(&mut s.trn_dub, t("trn.dub"))));
        if s.trn_dub {
            s.trn_translate = true;
            s.trn_timestamps = true;
        }
        if s.trn_translate {
            row(ui, p, t("trn.target"), |ui| {
                super::lang_combo(ui, "trn-tgt", &mut s.trn_target_lang);
            });
            let eng = [("gemini", "Gemini".to_string()), ("local", t("vt.local_server").to_string())];
            row(ui, p, t("vt.translate_engine"), |ui| segmented(ui, p, &mut s.trn_translate_engine, &eng, None));
            if s.trn_translate_engine == "local" {
                self.local_server(ui, p, "llm", &mut s.local_llm_url, &mut s.local_llm_model, None);
                hint(ui, p, t("vt.local_llm_hint"));
            } else {
                row(ui, p, t("vt.translate_model"), |ui| model_combo(ui, p, "vt-tr", &mut s.trn_translate_model, "text"));
                row(ui, p, "", |ui| ui.checkbox(&mut s.trn_review, t("trn.review")));
                hint(ui, p, t("trn.translate_hint"));
            }
            ui.add_space(4.0);
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_auto_glossary, t("vt.auto_glossary")));
            if s.trn_auto_glossary {
                row(ui, p, t("vt.gloss_model"), |ui| {
                    model_combo(ui, p, "vt-gloss", &mut s.trn_gloss_model, "text");
                });
                row(ui, p, "", |ui| ui.checkbox(&mut s.trn_gloss_search, t("vt.gloss_search")));
                row(ui, p, "", |ui| ui.checkbox(&mut s.trn_gloss_pause, t("vt.gloss_pause")));
                hint(ui, p, t("vt.auto_glossary_hint"));
            }
        }
        if s.trn_dub && media {
            ui.add_space(4.0);
            let eng = [("gemini", "Gemini TTS".to_string()), ("local", t("vt.local_server").to_string())];
            row(ui, p, t("vt.tts_engine"), |ui| segmented(ui, p, &mut s.trn_tts_engine, &eng, None));
        }
        if s.trn_dub && media && s.trn_tts_engine == "local" {
            self.local_server(ui, p, "tts", &mut s.local_tts_url, &mut s.local_tts_model, Some(&mut s.local_tts_voice));
            hint(ui, p, t("vt.local_tts_hint"));
        }
        if s.trn_dub && media && s.trn_tts_engine != "local" {
            row(ui, p, t("trn.tts_model"), |ui| {
                model_combo(ui, p, "trn-tts", &mut s.trn_tts_model, "tts");
            });
            row(ui, p, t("trn.voice"), |ui| {
                egui::ComboBox::from_id_salt("trn-voice").width(150.0).selected_text(&s.trn_tts_voice).show_ui(ui, |ui| {
                    for v in crate::catalog::voices() {
                        ui.selectable_value(&mut s.trn_tts_voice, v.clone(), v);
                    }
                });
            });
            row(ui, p, t("trn.speaker_voices"), |ui| ui.add(egui::TextEdit::singleline(&mut s.trn_speaker_voices).desired_width(ui.available_width())));
            hint(ui, p, t("trn.speaker_voices_hint"));
            row(ui, p, "", |ui| ui.add_enabled(s.trn_diarization, egui::Checkbox::new(&mut s.trn_voice_design, t("vt.voice_design"))));
            hint(ui, p, t("vt.voice_design_hint"));
            row(ui, p, t("trn.style"), |ui| ui.add(egui::TextEdit::singleline(&mut s.trn_tts_style).desired_width(ui.available_width())));
        }
        if s.trn_dub && media {
            row(ui, p, t("trn.max_speed"), |ui| ui.add(egui::Slider::new(&mut s.trn_max_speed, 1.0..=1.6).step_by(0.05).suffix("×")));
            row(ui, p, "", |ui| ui.add_enabled(crate::stems::AVAILABLE, egui::Checkbox::new(&mut s.trn_bg_separate, t("trn.bg_separate"))));
            if !crate::stems::AVAILABLE {
                hint(ui, p, t("stems.unavailable"));
            } else if s.trn_bg_separate {
                hint(ui, p, t("trn.bg_separate_hint"));
            }
            if !(s.trn_bg_separate && crate::stems::AVAILABLE) {
                row(ui, p, t("trn.bg"), |ui| ui.add(egui::Slider::new(&mut s.trn_bg_volume, 0.0..=0.5).step_by(0.01).custom_formatter(|v, _| format!("{:.0}%", v * 100.0))));
            }
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_keep_original, t("trn.keep_original")));
            hint(ui, p, t("trn.dub_hint"));
        }
        ui.add_space(8.0);
    }


    /// Сценарії перекладу відео: від локального безкоштовного до преміум, з оцінкою вартості й етапами.
    fn trn_scenario(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        if s.trn_source == "dialogue" || !section_header(ui, p, "vt-scen", t("vt.h"), true) {
            return;
        }
        ui.add_space(6.0);
        let cur = crate::vtx::current(s);
        let mut pick: Option<&str> = None;
        for pair in crate::vtx::PRESETS.chunks(2) {
            ui.columns(2, |cols| {
                for (k, id) in pair.iter().enumerate() {
                    let ui = &mut cols[k];
                    let mut tmp = s.clone();
                    crate::vtx::apply(&mut tmp, id);
                    let (now, next) = crate::vtx::estimate(&tmp);
                    let sel = cur == Some(*id);
                    let price = if now == 0.0 { t("vt.free").to_string() } else { per_min_text(now, next, &crate::vtx::price_change(&tmp)) };
                    let frame = egui::Frame::new().fill(if sel { p.accent_dim } else { p.raised })
                        .stroke(egui::Stroke::new(1.0_f32, if sel { p.accent } else { p.border })).corner_radius(6.0).inner_margin(8.0);
                    let r = frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(96.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(t(&format!("vt.p_{id}"))).font(semibold(13.0)).color(p.text));
                            ui.add(egui::Label::new(RichText::new(price).font(ui_font(11.5)).color(if now == 0.0 { p.ok } else { p.text2 })).wrap());
                            ui.add(egui::Label::new(RichText::new(t(&format!("vt.d_{id}"))).font(ui_font(11.0)).color(p.text3)).wrap());
                        });
                    }).response;
                    let r = ui.interact(r.rect, ui.id().with(("vt-card", *id)), egui::Sense::click());
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        pick = Some(id);
                    }
                }
            });
            ui.add_space(6.0);
        }
        if let Some(id) = pick {
            crate::vtx::apply(s, id);
        }
        ui.add_space(4.0);
        let (now, next) = crate::vtx::estimate(s);
        let label = match cur { Some(id) => t(&format!("vt.p_{id}")).to_string(), None => t("vt.custom").to_string() };
        let later = match crate::vtx::price_change(s) {
            Some(d) if (next - now).abs() > 1e-6 => tf("vt.estimate_later", &[&d, &format!("{:.2}", next * 10.0)]),
            _ => String::new(),
        };
        hint(ui, p, &tf("vt.estimate", &[&label, &format!("{:.2}", now * 10.0), &later]));
        if s.trn_engine == "whisper" && crate::whisper::installed().is_empty() {
            hint(ui, p, t("vt.need_whisper"));
        }
        if s.trn_tts_engine == "local" || s.trn_translate_engine == "local" {
            hint(ui, p, t("vt.local_setup"));
        }
        // етапи обраного сценарію (до запуску)
        let mut preview = s.clone();
        if preview.trn_source == "file" && !std::path::Path::new(preview.trn_file.trim()).is_file() || preview.trn_url.trim().is_empty() && preview.trn_source == "url" {
            preview.trn_source = "url".into();
            preview.trn_url = "https://example.org/video".into();
        }
        if let Ok(spec) = self.trn_spec(&preview) {
            ui.add_space(2.0);
            let label = match crate::vtx::current(s) { Some(id) => t(&format!("vt.p_{id}")).to_string(), None => t("vt.custom").to_string() };
            self.trn_workflow(ui, p, &crate::vtx::plan(&spec), &format!("{} · {}", t("wf.planned"), label), false);
            ui.add_space(4.0);
        }
        row(ui, p, "", |ui| ui.checkbox(&mut s.trn_resume, t("vt.resume")));
        if s.trn_resume {
            if let Ok(spec) = self.trn_spec(s) {
                if let Some(k) = crate::transcribe::source_key(&spec.source) {
                    match unfinished_cached(&spec.out_root, &k) {
                        Some((dir, title)) => {
                            let what = if title.is_empty() { dir.file_name().unwrap_or_default().to_string_lossy().to_string() } else { title };
                            ui.add(egui::Label::new(RichText::new(tf("vt.resume_found", &[&what])).font(ui_font(11.5)).color(p.accent)).wrap());
                            hint(ui, p, &tf("vt.resume_folder", &[&dir.display()]));
                        }
                        None => hint(ui, p, t("vt.resume_new")),
                    }
                }
            }
        }
        row(ui, p, "", |ui| ui.checkbox(&mut s.trn_auto_mode, t("vt.auto_mode")));
        hint(ui, p, t("vt.auto_mode_hint"));
        row(ui, p, t("vt.cost_limit"), |ui| ui.add(egui::Slider::new(&mut s.trn_cost_limit, 0.0..=20.0).step_by(0.5)
            .custom_formatter(|v, _| if v == 0.0 { t("vt.no_limit").to_string() } else { format!("USD {v:.1}") })));
        hint(ui, p, t("vt.cost_limit_hint"));
        hint(ui, p, t("vt.price_note"));
        ui.add_space(8.0);
    }

    /// Адреса й модель локального OpenAI-сумісного сервера з перевіркою з'єднання.
    fn local_server(&mut self, ui: &mut egui::Ui, p: &Pal, kind: &str, url: &mut String, model: &mut String, voice: Option<&mut String>) {
        row(ui, p, t("vt.server"), |ui| ui.add(egui::TextEdit::singleline(url).desired_width(ui.available_width()).font(mono(12.0))));
        row(ui, p, t("vt.model"), |ui| ui.add(egui::TextEdit::singleline(model).desired_width(ui.available_width()).font(mono(12.0))));
        let has_voice = voice.is_some();
        if let Some(v) = voice {
            row(ui, p, t("trn.voice"), |ui| ui.add(egui::TextEdit::singleline(v).hint_text(t("vt.voice_auto")).desired_width(ui.available_width()).font(mono(12.0))));
        }
        if crate::vtx::insecure_remote(url) {
            ui.label(RichText::new(t("vt.insecure")).font(ui_font(11.5)).color(p.warn));
        }
        row(ui, p, "", |ui| {
            if button(ui, p, Some(Icon::Plug), t("vt.probe"), 0, 0.0, 24.0).clicked() {
                let (u, out, k) = (url.clone(), self.local_probe.clone(), kind.to_string());
                *out.lock().unwrap() = Some(format!("{k}|{}", t("sec.checking")));
                std::thread::spawn(move || {
                    let models = crate::vtx::local_models(&u);
                    let mut msg = match &models {
                        Ok(m) if m.is_empty() => t("vt.probe_empty").to_string(),
                        Ok(m) => tf("vt.probe_ok", &[&m.join(", ").chars().take(300).collect::<String>()]),
                        Err(e) => tf("vt.probe_fail", &[e]),
                    };
                    if has_voice {
                        if let Ok(v) = crate::vtx::local_voices(&u) {
                            msg.push_str(&format!("\n{}", tf("vt.probe_voices", &[&v.join(", ").chars().take(300).collect::<String>()])));
                        }
                    }
                    *out.lock().unwrap() = Some(format!("{k}|{msg}"));
                });
            }
        });
        if let Some(m) = self.local_probe.lock().unwrap().clone() {
            if let Some(msg) = m.strip_prefix(&format!("{kind}|")) {
                hint(ui, p, msg);
            }
        }
    }


    /// Хід поточного чи останнього завдання вгорі сторінки: етапи, пауза, скасування.
    fn trn_live(&mut self, ui: &mut egui::Ui, p: &Pal, running: bool) {
        // завдання зупинилось: виконуємо відкладений перезапуск з етапу
        if !running {
            if let Some(id) = self.trn_pending_restart.take() {
                self.trn_restart_from(id, false);
                return;
            }
        }
        let st = self.trn_job.state.lock().unwrap().clone();
        if st.steps.is_empty() || !(running || st.progress > 0.0 || st.error.is_some()) {
            return;
        }
        if !section_header(ui, p, "trn-live", t("wf.h_live"), true) {
            return;
        }
        ui.add_space(4.0);
        ui.add(egui::ProgressBar::new(st.progress).desired_width(ui.available_width()).text(RichText::new(&st.stage).font(ui_font(11.5))));
        if let Some(w) = &st.waiting {
            ui.add_space(4.0);
            let msg = if w == "cost" { tf("wf.wait_cost", &[&format!("{:.2}", st.cost_estimate)]) } else { t("wf.wait_review").to_string() };
            ui.add(egui::Label::new(RichText::new(msg).font(ui_font(12.5)).color(p.warn)).wrap());
            ui.horizontal(|ui| {
                if let Some(f) = &st.waiting_file {
                    if button(ui, p, Some(Icon::Document), t("wf.open_glossary"), 0, 0.0, 28.0).clicked() {
                        let _ = open::that(f);
                    }
                }
                if button(ui, p, Some(Icon::Play), t(if w == "cost" { "wf.confirm" } else { "wf.continue" }), 1, 0.0, 28.0).clicked() {
                    self.trn_job.resume.store(true, Ordering::Relaxed);
                }
                if button(ui, p, Some(Icon::Stop), t("trn.cancel"), 0, 0.0, 28.0).clicked() {
                    self.trn_job.cancel.store(true, Ordering::Relaxed);
                    self.trn_job.state.lock().unwrap().stage = t("trn.cancelling").into();
                }
            });
        }
        if let Some(e) = &st.error {
            ui.add(egui::Label::new(RichText::new(e).font(ui_font(12.0)).color(p.err)).wrap());
        }
        if let Some(act) = self.trn_workflow(ui, p, &st.steps, t("wf.h_live"), true) {
            match act {
                WfAction::Restart(id) => self.trn_restart_from(id, running),
                WfAction::Log(id) => self.trn_log_step = Some(id),
            }
        }
        if let Some(id) = &self.trn_pending_restart {
            hint(ui, p, &tf("wf.restart_pending", &[&t(&format!("wf.{id}"))]));
        }
        self.trn_step_log_window(ui.ctx(), p, &st);
        ui.add_space(8.0);
    }

    /// Перезапуск з етапу: цей і наступні етапи наново, попередні беруться з готового в тій самій теці.
    /// Якщо завдання ще йде, його зупиняємо й перезапускаємо, щойно зупиниться.
    fn trn_restart_from(&mut self, id: String, running: bool) {
        if running {
            self.trn_job.cancel.store(true, Ordering::Relaxed);
            self.trn_job.state.lock().unwrap().stage = t("trn.cancelling").into();
            self.trn_pending_restart = Some(id);
            return;
        }
        let s = self.sh.settings.lock().unwrap().clone();
        let folder = self.trn_job.state.lock().unwrap().folder.clone();
        match self.trn_spec(&s) {
            Ok(mut spec) => {
                spec.resume = true;
                spec.redo_from = id;
                spec.restart_dir = folder;
                let key = self.sh.secrets.get(crate::secrets::GEMINI_KEY);
                self.trn_job.start(spec, key);
            }
            Err(e) => self.trn_job.state.lock().unwrap().error = Some(e),
        }
    }

    /// Вікно з журналом одного етапу (правий клік на блоці).
    fn trn_step_log_window(&mut self, ctx: &egui::Context, p: &Pal, st: &crate::transcribe::JobState) {
        let Some(id) = self.trn_log_step.clone() else { return };
        let lines: Vec<String> = st.steps.iter().find(|s| s.id == id).map(|s| s.log.clone()).unwrap_or_default();
        let mut open = true;
        egui::Window::new(tf("wf.log_title", &[&t(&format!("wf.{id}"))]))
            .id(egui::Id::new("wf-step-log"))
            .open(&mut open)
            .default_size([560.0, 340.0])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                if lines.is_empty() {
                    hint(ui, p, t("wf.log_empty"));
                } else {
                    egui::ScrollArea::vertical().stick_to_bottom(true).max_height(300.0).show(ui, |ui| {
                        for l in &lines {
                            ui.add(egui::Label::new(RichText::new(l).font(mono(11.5)).color(p.text2)).wrap());
                        }
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if button(ui, p, Some(Icon::Document), t("wf.log_copy"), 0, 0.0, 28.0).clicked() {
                        ui.ctx().copy_text(lines.join("\n"));
                    }
                    if button(ui, p, Some(Icon::Refresh), t("wf.restart_here"), 1, 0.0, 28.0).clicked() {
                        let running = self.trn_job.state.lock().unwrap().running;
                        self.trn_restart_from(id.clone(), running);
                    }
                });
            });
        if !open {
            self.trn_log_step = None;
        }
    }

    /// Етапи завдання блок-схемою в ретро-піксельному стилі: блоки зі статусом, моделлю й прогресом,
    /// стрілки між ними; активний етап має «біжучу» рамку, а по стрілці до нього рухаються пакети даних.
    fn trn_workflow(&self, ui: &mut egui::Ui, p: &Pal, steps: &[crate::vtx::Step], title: &str, interactive: bool) -> Option<WfAction> {
        use crate::vtx::StepState;
        use egui::{pos2, vec2, Color32, Rect, Stroke};
        if steps.is_empty() {
            return None;
        }
        let mut action = None;
        // панель-«табло»: темніший фон, сітка точок, рядки розгортки, заголовок і лічильник етапів
        let (pad, head) = (12.0_f32, 26.0_f32);
        let outer_w = ui.available_width().floor();
        let w_all = outer_w - 2.0 * pad;
        let cols_est = if w_all >= 600.0 { 3 } else if w_all >= 380.0 { 2 } else { 1 };
        let rows_est = steps.len().div_ceil(cols_est) as f32;
        let outer_h = head + pad + rows_est * 60.0 + (rows_est - 1.0) * 26.0 + 4.0 + pad;
        let (panel, _) = ui.allocate_exact_size(vec2(outer_w, outer_h), egui::Sense::hover());
        {
            let bg = if p.dark { Color32::from_rgb(14, 17, 23) } else { Color32::from_rgb(236, 239, 244) };
            let pp = ui.painter_at(panel);
            pp.rect_filled(panel, 0.0, bg);
            let dot = if p.dark { Color32::from_rgba_unmultiplied(120, 140, 170, 38) } else { Color32::from_rgba_unmultiplied(60, 80, 110, 40) };
            let mut yy = panel.top() + head + 4.0;
            while yy < panel.bottom() - 2.0 {
                let mut xx = panel.left() + 4.0;
                while xx < panel.right() - 2.0 {
                    pp.rect_filled(Rect::from_min_size(pos2(xx, yy), vec2(1.0, 1.0)), 0.0, dot);
                    xx += 8.0;
                }
                yy += 8.0;
            }
            if p.dark {
                let scan = Color32::from_rgba_unmultiplied(0, 0, 0, 40);
                let mut yy = panel.top();
                while yy < panel.bottom() {
                    pp.line_segment([pos2(panel.left(), yy), pos2(panel.right(), yy)], Stroke::new(1.0_f32, scan));
                    yy += 3.0;
                }
            }
            // рядок заголовка
            let hr = Rect::from_min_size(panel.min, vec2(outer_w, head - 6.0));
            pp.rect_filled(hr, 0.0, if p.dark { Color32::from_rgb(22, 27, 36) } else { Color32::from_rgb(222, 227, 235) });
            pp.line_segment([pos2(panel.left(), hr.bottom()), pos2(panel.right(), hr.bottom())], Stroke::new(1.0_f32, p.divider));
            pp.text(pos2(panel.left() + pad, hr.center().y), egui::Align2::LEFT_CENTER, format!("> {}", title.to_uppercase()), pixel(8.0), p.text2);
            let done = steps.iter().filter(|s| s.state == StepState::Done).count();
            pp.text(pos2(panel.right() - pad, hr.center().y), egui::Align2::RIGHT_CENTER, format!("{done:02}/{:02}", steps.len()), pixel(8.0), p.text3);
            for (i, c) in [p.err, p.warn, p.accent].iter().enumerate() {
                let x = panel.right() - pad - 70.0 + i as f32 * 9.0;
                pp.rect_filled(Rect::from_min_size(pos2(x, hr.center().y - 2.5), vec2(5.0, 5.0)), 0.0, c.gamma_multiply(0.7));
            }
            pp.rect_stroke(panel, 0.0, Stroke::new(1.0_f32, p.divider), egui::StrokeKind::Inside);
        }
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(panel.left() + pad, panel.top() + head + pad - 6.0), vec2(w_all, outer_h - head - pad))));
        let ui = &mut inner;
        let cols = if w_all >= 600.0 { 3 } else if w_all >= 380.0 { 2 } else { 1 };
        let (gx, gy, bh) = (28.0_f32, 26.0_f32, 60.0_f32);
        let bw = ((w_all - gx * (cols as f32 - 1.0)) / cols as f32).floor();
        let rows = steps.len().div_ceil(cols);
        let (area, _) = ui.allocate_exact_size(vec2(w_all, rows as f32 * bh + (rows as f32 - 1.0) * gy + 4.0), egui::Sense::hover());
        let painter = ui.painter_at(area.expand(2.0));
        let time = ui.input(|i| i.time);
        let animate = steps.iter().any(|s| matches!(s.state, StepState::Running | StepState::Waiting));
        if animate {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
        }
        let colour = |st: StepState| -> Color32 {
            match st {
                StepState::Running => p.accent,
                StepState::Waiting => p.warn,
                StepState::Failed => p.err,
                StepState::Done => p.text2,
                StepState::Pending | StepState::Skipped => p.text3,
            }
        };
        let rect_of = |i: usize| -> Rect {
            let (r, c) = (i / cols, i % cols);
            Rect::from_min_size(pos2(area.left() + c as f32 * (bw + gx), area.top() + 2.0 + r as f32 * (bh + gy)).round(), vec2(bw, bh))
        };
        // пунктир уздовж відрізка; `phase` зсуває штрихи (анімація)
        let dashed = |a: egui::Pos2, b: egui::Pos2, st: Stroke, dash: f32, gap: f32, phase: f32| {
            let len = (b - a).length();
            if len < 0.5 {
                return;
            }
            let dir = (b - a) / len;
            let period = dash + gap;
            let mut t = -(phase.rem_euclid(period));
            while t < len {
                let (s0, s1) = (t.max(0.0), (t + dash).min(len));
                if s1 > s0 {
                    painter.line_segment([a + dir * s0, a + dir * s1], st);
                }
                t += period;
            }
        };
        // з'єднувачі: ламана від блоку i до блоку i+1
        for i in 0..steps.len().saturating_sub(1) {
            let (r0, r1) = (rect_of(i), rect_of(i + 1));
            let pts: Vec<egui::Pos2> = if i / cols == (i + 1) / cols {
                vec![pos2(r0.right(), r0.center().y), pos2(r1.left(), r1.center().y)]
            } else {
                let mid = r0.bottom() + gy / 2.0;
                vec![pos2(r0.center().x, r0.bottom()), pos2(r0.center().x, mid), pos2(r1.center().x, mid), pos2(r1.center().x, r1.top())]
            };
            let next = steps[i + 1].state;
            let active = matches!(next, StepState::Running | StepState::Waiting);
            let col = if active { colour(next) } else if steps[i].state == StepState::Done { p.text3 } else { p.divider };
            let st = Stroke::new(1.0_f32, col);
            for w in pts.windows(2) {
                if steps[i].state == StepState::Done || active {
                    painter.line_segment([w[0], w[1]], st);
                } else {
                    dashed(w[0], w[1], st, 3.0, 3.0, 0.0);
                }
            }
            // піксельний наконечник стрілки
            let end = *pts.last().unwrap();
            let prev = pts[pts.len() - 2];
            let d = (end - prev).normalized();
            let n = vec2(-d.y, d.x);
            for k in 0..4 {
                let c = end - d * (k as f32 + 1.0);
                let half = k as f32;
                painter.rect_filled(Rect::from_center_size(c + n * 0.0, vec2(1.0, 1.0) + n.abs() * (2.0 * half)), 0.0, col);
            }
            // пакети даних, що біжать до активного етапу
            if active {
                let lens: Vec<f32> = pts.windows(2).map(|w| (w[1] - w[0]).length()).collect();
                let total: f32 = lens.iter().sum();
                for k in 0..3 {
                    let mut t = ((time as f32 * 40.0) + k as f32 * total / 3.0).rem_euclid(total);
                    for (j, l) in lens.iter().enumerate() {
                        if t <= *l {
                            let pnt = pts[j] + (pts[j + 1] - pts[j]).normalized() * t;
                            painter.rect_filled(Rect::from_center_size(pnt.round(), vec2(3.0, 3.0)), 0.0, col);
                            break;
                        }
                        t -= l;
                    }
                }
            }
        }
        // блоки
        for (i, st) in steps.iter().enumerate() {
            let r = rect_of(i);
            let col = colour(st.state);
            let blink = ((time * 2.0) as i64) % 2 == 0;
            painter.rect_filled(r, 0.0, p.raised);
            match st.state {
                StepState::Running => {
                    // «біжуча» рамка
                    let ph = time as f32 * 18.0;
                    let st2 = Stroke::new(1.0_f32, col);
                    dashed(r.left_top(), r.right_top(), st2, 5.0, 3.0, -ph);
                    dashed(r.right_top(), r.right_bottom(), st2, 5.0, 3.0, -ph);
                    dashed(r.right_bottom(), r.left_bottom(), st2, 5.0, 3.0, -ph);
                    dashed(r.left_bottom(), r.left_top(), st2, 5.0, 3.0, -ph);
                }
                StepState::Pending | StepState::Skipped => {
                    let st2 = Stroke::new(1.0_f32, p.divider);
                    dashed(r.left_top(), r.right_top(), st2, 3.0, 3.0, 0.0);
                    dashed(r.right_top(), r.right_bottom(), st2, 3.0, 3.0, 0.0);
                    dashed(r.right_bottom(), r.left_bottom(), st2, 3.0, 3.0, 0.0);
                    dashed(r.left_bottom(), r.left_top(), st2, 3.0, 3.0, 0.0);
                }
                _ => {
                    let c = if st.state == StepState::Waiting && !blink { p.divider } else { col };
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0_f32, c), egui::StrokeKind::Inside);
                }
            }
            // піксельні «заклепки» в кутах
            for c in [r.left_top(), r.right_top() - vec2(3.0, 0.0), r.left_bottom() - vec2(0.0, 3.0), r.right_bottom() - vec2(3.0, 3.0)] {
                painter.rect_filled(Rect::from_min_size(c, vec2(3.0, 3.0)), 0.0, if matches!(st.state, StepState::Pending | StepState::Skipped) { p.divider } else { col });
            }
            let tag = match st.state {
                StepState::Done => "OK",
                StepState::Running => "RUN",
                StepState::Waiting => "WAIT",
                StepState::Failed => "ERR",
                StepState::Skipped => "SKIP",
                StepState::Pending => "...",
            };
            let x = r.left() + 8.0;
            let mut y = r.top() + 8.0;
            let num = format!("{:02}", i + 1);
            let g = painter.layout_no_wrap(num, pixel(8.0), p.text3);
            let nw = g.size().x;
            painter.galley(pos2(x, y), g, p.text3);
            let tag_col = if st.state == StepState::Waiting && !blink { p.text3 } else { col };
            let tag_g = painter.layout_no_wrap(format!("[{tag}]"), pixel(8.0), tag_col);
            let tw = tag_g.size().x;
            painter.galley(pos2(r.right() - 8.0 - tw, r.bottom() - 16.0), tag_g, tag_col);
            let title_col = if matches!(st.state, StepState::Pending | StepState::Skipped) { p.text2 } else { p.text };
            let max_title = (r.width() - 16.0 - nw - 8.0 - 10.0).max(20.0);
            let mut title = t(&format!("wf.{}", st.id)).to_uppercase();
            let mut g = painter.layout_no_wrap(title.clone(), pixel(8.0), title_col);
            while g.size().x > max_title && title.chars().count() > 3 {
                title = title.chars().take(title.chars().count() - 2).collect::<String>() + ".";
                g = painter.layout_no_wrap(title.clone(), pixel(8.0), title_col);
            }
            let title_w = g.size().x;
            painter.galley(pos2(x + nw + 8.0, y), g, title_col);
            if st.state == StepState::Running && blink {
                painter.rect_filled(Rect::from_min_size(pos2(x + nw + 10.0 + title_w, y), vec2(6.0, 8.0)), 0.0, col);
            }
            y += 16.0;
            // модель або рушій
            let fit = |text: &str, font: egui::FontId, maxw: f32| -> String {
                let mut s = text.to_string();
                while painter.layout_no_wrap(s.clone(), font.clone(), p.text3).size().x > maxw && s.chars().count() > 2 {
                    s = s.chars().take(s.chars().count() - 2).collect::<String>() + "…";
                }
                s
            };
            let inner = r.width() - 16.0;
            painter.text(pos2(x, y), egui::Align2::LEFT_TOP, fit(&st.detail, mono(10.5), inner), mono(10.5), p.text3);
            y += 16.0;
            let inner = inner - tw - 8.0;
            if st.state == StepState::Running {
                // сегментований індикатор; поруч хід етапу («частин 3 з 24 · 2:15»), якщо він є
                let note_w = if st.note.is_empty() { 36.0 } else { (inner * 0.5).min(170.0) };
                let n = ((inner - note_w) / 6.0).floor().max(4.0) as usize;
                let filled = (st.progress * n as f32).round() as usize;
                // поки готового немає, біжить «хвиля»: видно, що робота йде
                let t_now = ui.input(|i| i.time);
                let wave = ((t_now * 10.0) as usize) % (n + 4);
                for k in 0..n {
                    let on = k < filled || (k == filled && blink && st.progress < 1.0);
                    let waving = filled == 0 && k + 4 > wave && k <= wave;
                    let c = if on { col } else if waving { col.gamma_multiply(0.45) } else { p.divider };
                    painter.rect_filled(Rect::from_min_size(pos2(x + k as f32 * 6.0, y + 2.0), vec2(4.0, 6.0)), 0.0, c);
                }
                let tx = x + n as f32 * 6.0 + 6.0;
                if !st.note.is_empty() {
                    painter.text(pos2(tx, y), egui::Align2::LEFT_TOP, fit(&st.note, mono(10.5), note_w - 6.0), mono(10.5), col);
                } else if st.progress > 0.0 {
                    painter.text(pos2(tx - 2.0, y + 1.0), egui::Align2::LEFT_TOP, format!("{:.0}%", st.progress * 100.0), pixel(8.0), col);
                }
            } else {
                let note = if st.state == StepState::Skipped { t("wf.skipped").to_string() } else { st.note.clone() };
                if !note.is_empty() {
                    painter.text(pos2(x, y), egui::Align2::LEFT_TOP, fit(&note, mono(10.5), inner), mono(10.5), if st.state == StepState::Done { p.text2 } else { p.text3 });
                }
            }
            let sense = if interactive { egui::Sense::click() } else { egui::Sense::hover() };
            let resp = ui.interact(r, ui.id().with(("wf-step", i)), sense);
            let tip = format!("{}\n{}{}{}", t(&format!("wf.{}", st.id)), st.detail,
                              if st.note.is_empty() { String::new() } else { format!("\n{}", st.note) },
                              if interactive { format!("\n\n{}", t("wf.click_tip")) } else { String::new() });
            let resp = if interactive { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
            let resp = resp.on_hover_text(tip);
            if interactive {
                // правий клік: журнал етапу; лівий: меню дій
                if resp.secondary_clicked() {
                    action = Some(WfAction::Log(st.id.to_string()));
                }
                let pid = ui.id().with(("wf-menu", i));
                if resp.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(pid));
                }
                #[allow(deprecated)]
                egui::popup_below_widget(ui, pid, &resp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    ui.set_min_width(260.0);
                    if ui.button(t("wf.restart_here")).on_hover_text(t("wf.restart_here_tip")).clicked() {
                        action = Some(WfAction::Restart(st.id.to_string()));
                    }
                    if ui.button(t("wf.show_log")).clicked() {
                        action = Some(WfAction::Log(st.id.to_string()));
                    }
                });
            }
        }
        action
    }

    fn trn_glossary(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        if !section_header(ui, p, "trn-gloss", t("trn.h_glossary"), false) {
            return;
        }
        ui.add_space(6.0);
        row(ui, p, t("trn.gloss_file"), |ui| {
            ui.add(egui::TextEdit::singleline(&mut s.trn_glossary_file).desired_width(ui.available_width() - 150.0));
            if button(ui, p, None, t("btn.choose"), 0, 0.0, 26.0).clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("txt, csv, tsv", &["txt", "csv", "tsv"]).pick_file() {
                    s.trn_glossary_file = f.display().to_string();
                }
            }
            if !s.trn_glossary_file.is_empty() && button(ui, p, None, t("trn.gloss_open"), 0, 0.0, 26.0).clicked() {
                let _ = open::that(&s.trn_glossary_file);
            }
        });
        hint(ui, p, t("trn.gloss_hint"));
        ui.add_space(4.0);
        ui.label(RichText::new(t("trn.gloss_topic")).font(ui_font(12.5)).color(p.text2));
        ui.add(egui::TextEdit::multiline(&mut s.trn_gloss_topic).hint_text(t("trn.gloss_topic_hint")).desired_rows(2).desired_width(ui.available_width()));
        let transcript = self.trn_job.state.lock().unwrap().folder.clone().map(|f| f.join("transcript.txt")).filter(|f| f.is_file());
        if transcript.is_some() {
            row(ui, p, "", |ui| ui.checkbox(&mut self.gloss_from_text, t("trn.gloss_from_text")));
        }
        let busy = self.tool_busy.load(Ordering::Relaxed);
        if ui.add_enabled(!busy && !s.trn_gloss_topic.trim().is_empty(), egui::Button::new(t("trn.gloss_make"))).clicked() {
            let key = self.sh.secrets.get(crate::secrets::GEMINI_KEY);
            let (topic, model, src, tgt) = (s.trn_gloss_topic.clone(), s.trn_text_model.clone(), s.source_lang.clone(), s.target_lang.clone());
            let sample = if self.gloss_from_text { transcript.and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default() } else { String::new() };
            let dir = std::path::PathBuf::from(&s.output_dir).join("glossaries");
            let target = self.gloss_result.clone();
            self.tool_task(move |_| {
                if key.trim().is_empty() { return Err(t("trn.no_key").into()); }
                let c = crate::genai::Client::new(&key);
                let (text, n, _) = crate::refine::build_glossary(&c, &model, &topic, &src, &tgt, &sample, true, 150).map_err(|e| e.to_string())?;
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let name: String = topic.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect::<String>().split('_').filter(|x| !x.is_empty()).take(8).collect::<Vec<_>>().join("_");
                let path = dir.join(format!("{}_{}-{}.txt", if name.is_empty() { "glossary".into() } else { name }, src, tgt));
                std::fs::write(&path, text).map_err(|e| e.to_string())?;
                *target.lock().unwrap() = Some(path.display().to_string());
                Ok(tf("trn.gloss_done", &[&n, &path.display()]))
            });
        }
        if let Some(path) = self.gloss_result.lock().unwrap().take() {
            s.trn_glossary_file = path;
        }
        hint(ui, p, t("trn.gloss_make_hint"));
        let msg = self.tool_msg.lock().unwrap().clone();
        if !msg.is_empty() {
            hint(ui, p, &msg);
        }
        ui.add_space(8.0);
    }

    fn trn_tools(&mut self, ui: &mut egui::Ui, p: &Pal) {
        if !section_header(ui, p, "trn-tools", t("trn.h_tools"), false) {
            return;
        }
        ui.add_space(6.0);
        if self.tool_versions.is_none() {
            self.tool_versions = Some((tools::version(Tool::Ffmpeg), tools::version(Tool::YtDlp), crate::stems::model_status().1));
        }
        let (ff, yt, demucs) = self.tool_versions.clone().unwrap_or_default();
        let busy = self.tool_busy.load(Ordering::Relaxed);
        let show = |v: &Option<String>| v.clone().unwrap_or_else(|| t("trn.not_found").into());
        let state = |ui: &mut egui::Ui, txt: String, ok: bool| {
            ui.label(RichText::new(txt).font(mono(11.0)).color(if ok { p.text2 } else { p.warn }));
        };
        // ffmpeg
        row(ui, p, "ffmpeg", |ui| state(ui, show(&ff), ff.is_some()));
        if cfg!(windows) {
            row(ui, p, "", |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if button(ui, p, Some(Icon::Refresh), if ff.is_some() { t("comp.update") } else { t("comp.download") }, 0, 0.0, 24.0).clicked() {
                        self.tool_task(|cb| tools::install_ffmpeg(cb).map(|p| p.display().to_string()));
                    }
                });
            });
        }
        // yt-dlp
        row(ui, p, "yt-dlp", |ui| state(ui, show(&yt), yt.is_some()));
        row(ui, p, "", |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if button(ui, p, Some(Icon::Refresh), if yt.is_some() { t("comp.update") } else { t("comp.download") }, 0, 0.0, 24.0).clicked() {
                    if yt.is_some() {
                        self.tool_task(|_| tools::update_ytdlp());
                    } else {
                        self.tool_task(|cb| tools::install_ytdlp(cb).map(|p| p.display().to_string()));
                    }
                }
            });
        });
        // HT-Demucs: фон без голосу для озвучки
        let dm = if !crate::stems::AVAILABLE {
            t("comp.not_in_build").to_string()
        } else if demucs > 0 {
            tf("comp.downloaded", &[&format!("{:.0}", demucs as f64 / 1e6)])
        } else {
            t("comp.not_downloaded").to_string()
        };
        row(ui, p, "HT-Demucs", |ui| state(ui, dm, crate::stems::AVAILABLE && demucs > 0));
        if crate::stems::AVAILABLE {
            row(ui, p, "", |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if button(ui, p, Some(Icon::Refresh), if demucs > 0 { t("comp.update") } else { t("comp.download") }, 0, 0.0, 24.0).clicked() {
                        self.tool_task(|cb| crate::stems::download_model(&|d, t| cb(d, t)).map(|_| "HT-Demucs".to_string()));
                    }
                    if demucs > 0 && button(ui, p, Some(Icon::Close), t("comp.delete"), 0, 0.0, 24.0).clicked() {
                        self.tool_task(|_| crate::stems::delete_model().map(|b| tf("comp.freed", &[&format!("{:.0}", b as f64 / 1e6)])));
                    }
                });
            });
        }
        // DeepFilterNet: вбудований
        row(ui, p, "DeepFilterNet 3", |ui| state(ui, if crate::voicefx::AVAILABLE { t("comp.builtin") } else { t("comp.not_in_build") }.to_string(), crate::voicefx::AVAILABLE));
        ui.add_space(4.0);
        row(ui, p, "", |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if button(ui, p, Some(Icon::Refresh), t("comp.update_all"), 1, 0.0, 26.0).clicked() {
                    let (have_yt, have_dm) = (yt.is_some(), demucs > 0);
                    self.tool_task(move |cb| {
                        let mut done = Vec::new();
                        if cfg!(windows) {
                            tools::install_ffmpeg(cb)?;
                            done.push("ffmpeg");
                        }
                        if have_yt { tools::update_ytdlp()?; } else { tools::install_ytdlp(cb)?; }
                        done.push("yt-dlp");
                        if have_dm && crate::stems::AVAILABLE {
                            crate::stems::download_model(&|d, t| cb(d, t))?;
                            done.push("HT-Demucs");
                        }
                        Ok(done.join(", "))
                    });
                }
                if button(ui, p, Some(Icon::Folder), t("trn.tools_folder"), 0, 0.0, 26.0).clicked() {
                    let d = tools::tools_dir();
                    let _ = std::fs::create_dir_all(&d);
                    let _ = open::that(d);
                }
            });
        });
        let msg = self.tool_msg.lock().unwrap().clone();
        if !msg.is_empty() {
            hint(ui, p, &msg);
        }
        if busy {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
        hint(ui, p, t("trn.tools_hint"));
        ui.add_space(8.0);
    }
    pub(super) fn tool_task(&mut self, f: impl FnOnce(&dyn Fn(u64, u64)) -> Result<String, String> + Send + 'static) {
        let (msg, busy) = (self.tool_msg.clone(), self.tool_busy.clone());
        busy.store(true, Ordering::Relaxed);
        *msg.lock().unwrap() = t("trn.tool_working").into();
        self.tool_versions = None;
        std::thread::spawn(move || {
            let m2 = msg.clone();
            let cb = move |done: u64, total: u64| {
                if total > 0 {
                    *m2.lock().unwrap() = format!("{} {:.0}%", t("trn.tool_working"), done as f64 * 100.0 / total as f64);
                }
            };
            let r = f(&cb);
            *msg.lock().unwrap() = match r {
                Ok(s) => tf("trn.tool_ok", &[&s]),
                Err(e) => tf("trn.tool_err", &[&e]),
            };
            busy.store(false, Ordering::Relaxed);
        });
    }

    pub(super) fn trn_spec(&self, s: &Settings) -> Result<JobSpec, String> {
        let source = match s.trn_source.as_str() {
            "url" => {
                if s.trn_url.trim().is_empty() { return Err(t("trn.need_url").into()); }
                if tools::find(Tool::YtDlp).is_none() { return Err(t("trn.need_ytdlp").into()); }
                Source::Url(s.trn_url.trim().to_string())
            }
            "dialogue" => {
                let d = self.sh.dialogue.lock().unwrap();
                let title = d.folder.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Dialogue".into());
                let tr = d.to_transcript(&title);
                if tr.segments.is_empty() { return Err(t("trn.dialogue_empty").into()); }
                Source::Text { title, transcript: tr }
            }
            _ => {
                let p = std::path::PathBuf::from(s.trn_file.trim());
                if !p.is_file() { return Err(t("trn.need_file").into()); }
                Source::File(p)
            }
        };
        if !matches!(source, Source::Text { .. }) && (tools::find(Tool::Ffmpeg).is_none() || tools::find(Tool::Ffprobe).is_none()) {
            return Err(t("trn.need_ffmpeg").into());
        }
        let codes: Vec<String> = match s.trn_language.as_str() {
            "auto" | "" => vec![],
            l => l.split(',').map(|c| match c.trim() { "uk" => "uk-UA".to_string(), "en" => "en-GB".to_string(), o => o.to_string() }).collect(),
        };
        let mut g = s.clone();
        if !s.trn_glossary_file.trim().is_empty() {
            g.glossary_file = s.trn_glossary_file.trim().to_string();
            g.glossary_text.clear();
        }
        // виведені з обігу моделі замінюються за каталогом, з приміткою в журналі
        let notes = std::cell::RefCell::new(Vec::<String>::new());
        let resolve = |m: &str| -> String {
            let (id, note) = crate::catalog::resolve(m.trim());
            if let Some(n) = note { notes.borrow_mut().push(n); }
            id
        };
        let speaker_voices: Vec<String> = s.trn_speaker_voices.split(',').map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect();
        Ok(JobSpec {
            source,
            out_root: std::path::PathBuf::from(&s.output_dir),
            language_codes: codes,
            diarization: s.trn_diarization,
            timestamps: s.trn_timestamps,
            smart: s.trn_smart,
            vocabulary: if s.trn_use_glossary { g.glossary_terms(200) } else { vec![] },
            context: s.trn_context.clone(),
            proofread: s.trn_proofread,
            search: s.trn_search,
            summary_short: s.trn_summary_short,
            summary_detailed: s.trn_summary_detailed,
            summary_lang: s.trn_summary_lang.clone(),
            text_model: s.trn_text_model.clone(),
            thinking: s.trn_thinking.clone(),
            pdf_engine: s.trn_pdf_engine.clone(),
            keep_audio: s.trn_keep_audio,
            translate: s.trn_translate || s.trn_dub,
            dub: s.trn_dub && s.trn_source != "dialogue",
            target_lang: s.trn_target_lang.clone(),
            review: s.trn_review,
            dub_opts: crate::dub::DubOpts {
                tts_model: s.trn_tts_model.clone(),
                voice: s.trn_tts_voice.clone(),
                speaker_voices: if s.trn_diarization { speaker_voices } else { vec![] },
                style: s.trn_tts_style.clone(),
                max_speed: s.trn_max_speed,
                engine: s.trn_tts_engine.clone(),
                local_url: s.local_tts_url.trim().to_string(),
                local_model: s.local_tts_model.trim().to_string(),
                local_voice: s.local_tts_voice.trim().to_string(),
                voice_design: s.trn_voice_design && s.trn_diarization,
                designed: vec![],
            },
            bg_volume: s.trn_bg_volume,
            keep_original_track: s.trn_keep_original,
            bg_separate: s.trn_bg_separate && crate::stems::AVAILABLE,
            profile: crate::transcribe::ProfileRef {
                left: g.source_lang.clone(),
                right: g.target_lang.clone(),
                instr_fwd: if g.instructions_enabled { g.instructions_text.clone() } else { String::new() },
                instr_rev: if g.instructions_enabled { g.instructions_text_rev.clone() } else { String::new() },
                glossary_text: g.glossary_text.clone(),
                glossary_file: g.glossary_file.clone(),
            },
            engine: s.trn_engine.clone(),
            whisper_model: s.trn_whisper_model.clone(),
            meeting: false,
            folder: None,
            auto_glossary: s.trn_auto_glossary,
            gloss_model: s.trn_gloss_model.clone(),
            gloss_search: s.trn_gloss_search,
            gloss_pause: s.trn_gloss_pause,
            translate_engine: s.trn_translate_engine.clone(),
            local_llm_url: s.local_llm_url.trim().to_string(),
            local_llm_model: s.local_llm_model.trim().to_string(),
            cost_limit: if s.trn_dub || s.trn_translate { s.trn_cost_limit as f64 } else { 0.0 },
            cost_per_min: crate::vtx::estimate_today(s),
            auto_mode: s.trn_auto_mode,
            asr_model: resolve(&s.trn_asr_model),
            proof_model: resolve(&s.trn_proof_model),
            translate_model: resolve(&s.trn_translate_model),
            voice_model: resolve(&s.trn_voice_model),
            notes: notes.into_inner(),
            resume: s.trn_resume,
            redo_from: String::new(),
            restart_dir: None,
        })
    }

    fn trn_run(&mut self, ui: &mut egui::Ui, p: &Pal, s: &Settings, running: bool) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if running {
                if button(ui, p, Some(Icon::Stop), t("trn.cancel"), 0, 0.0, 30.0).clicked() {
                    self.trn_job.cancel.store(true, Ordering::Relaxed);
                    self.trn_job.state.lock().unwrap().stage = t("trn.cancelling").into();
                    self.trn_pending_restart = None;
                }
            } else {
                if button(ui, p, Some(Icon::Play), t("trn.start"), 1, 0.0, 30.0).clicked() {
                    match self.trn_spec(s) {
                        Ok(spec) => {
                            let key = self.sh.secrets.get(crate::secrets::GEMINI_KEY);
                            self.trn_job.start(spec, key);
                        }
                        Err(e) => self.trn_job.state.lock().unwrap().error = Some(e),
                    }
                }
                // з нуля: нова тека, нічого не береться з попереднього запуску
                if button(ui, p, Some(Icon::Refresh), t("wf.fresh"), 0, 0.0, 30.0).on_hover_text(t("wf.fresh_tip")).clicked() {
                    match self.trn_spec(s) {
                        Ok(mut spec) => {
                            spec.resume = false;
                            let key = self.sh.secrets.get(crate::secrets::GEMINI_KEY);
                            self.trn_job.start(spec, key);
                        }
                        Err(e) => self.trn_job.state.lock().unwrap().error = Some(e),
                    }
                }
            }
        });
        let st = self.trn_job.state.lock().unwrap().clone();
        if running || st.progress > 0.0 || st.error.is_some() {
            ui.add_space(6.0);
            ui.add(egui::ProgressBar::new(st.progress).desired_width(ui.available_width()).text(RichText::new(&st.stage).font(ui_font(11.5))));
        }
        if let Some(e) = &st.error {
            ui.label(RichText::new(e).font(ui_font(12.0)).color(p.err));
        }
        for l in st.log.iter().rev().take(6).rev() {
            ui.label(RichText::new(l).font(mono(10.5)).color(p.text3));
        }
        if !st.files.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(t("trn.results")).font(semibold(12.0)).color(p.text2));
            for f in &st.files {
                let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if ui.link(RichText::new(name).font(ui_font(12.0))).clicked() {
                    let _ = open::that(f);
                }
            }
            if let Some(folder) = &st.folder {
                if button(ui, p, Some(Icon::Folder), t("trn.open_folder"), 0, 0.0, 26.0).clicked() {
                    let _ = open::that(folder);
                }
            }
        }
        if !st.preview.is_empty() {
            ui.add_space(6.0);
            egui::ScrollArea::vertical().id_salt("trn-preview").max_height(260.0).show(ui, |ui| {
                let mut txt = st.preview.clone();
                ui.add(egui::TextEdit::multiline(&mut txt).font(ui_font(12.0)).interactive(false).desired_width(ui.available_width()));
            });
        }
    }
}

// ================================================================ наради, Whisper, оновлення
impl App {
    /// Після зупинки запису наради: одразу транскрибувати й підсумувати (якщо зараз ніщо інше не виконується).
    pub(super) fn poll_meeting(&mut self) {
        if self.trn_job.state.lock().unwrap().running {
            return;
        }
        let Some(done) = self.sh.meeting_done.lock().unwrap().take() else { return };
        let path = done.path.clone();
        let mut s = self.sh.settings.lock().unwrap().clone();
        let key = self.sh.secrets.get(crate::secrets::GEMINI_KEY);
        // є живий транскрипт: одразу підсумок з нього (швидко), якщо не попросили перерозпізнати весь запис
        if let Some(tr) = done.live.filter(|_| !s.meet_retranscribe) {
            if key.trim().is_empty() {
                self.sh.status(t("meet.live_saved_no_key").into(), crate::gemini::Level::Info);
                return;
            }
            let mut spec = crate::transcribe::JobSpec {
                source: crate::transcribe::Source::Text { title: tr.title.clone(), transcript: tr },
                out_root: std::path::PathBuf::from(&s.output_dir),
                folder: path.parent().map(|p| p.to_path_buf()),
                proofread: s.trn_proofread,
                search: s.trn_search,
                summary_short: s.trn_summary_short,
                summary_detailed: true,
                summary_lang: s.trn_summary_lang.clone(),
                text_model: s.trn_text_model.clone(),
                thinking: s.trn_thinking.clone(),
                pdf_engine: s.trn_pdf_engine.clone(),
                context: s.trn_context.clone(),
                meeting: true,
                ..Default::default()
            };
            spec.keep_audio = true;
            self.trn_job.start(spec, key);
            self.sh.status(t("meet.transcribing").into(), crate::gemini::Level::Info);
            return;
        }
        s.trn_source = "file".into();
        s.trn_file = path.display().to_string();
        s.trn_translate = false;
        s.trn_dub = false;
        match self.trn_spec(&s) {
            Ok(mut spec) => {
                spec.meeting = true;
                spec.folder = path.parent().map(|p| p.to_path_buf());
                spec.timestamps = true;
                spec.diarization = s.trn_engine == "gemini";
                spec.smart = false;
                spec.summary_detailed = true;
                spec.keep_audio = true;
                self.trn_job.start(spec, key);
                self.sh.status(t("meet.transcribing").into(), crate::gemini::Level::Info);
            }
            Err(e) => self.sh.status(tf("meet.failed", &[&e]), crate::gemini::Level::Warn),
        }
    }

    fn trn_meeting(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings, job_running: bool) {
        if !section_header(ui, p, "trn-meet", t("meet.h"), true) {
            return;
        }
        ui.add_space(6.0);
        let rec = self.sh.meeting_info();
        ui.add_enabled_ui(rec.is_none(), |ui| {
            let mut srcs = vec![("loopback", t("aud.k_loopback").to_string()), ("device", t("meet.src_device").to_string())];
            if cfg!(windows) {
                srcs.insert(0, ("system", t("aud.k_system").to_string()));
            }
            row(ui, p, t("meet.others"), |ui| segmented(ui, p, &mut s.meet_source, &srcs, None));
            if s.meet_source != "system" {
                let devs = if s.meet_source == "loopback" { self.outputs.clone() } else { self.inputs.clone() };
                row(ui, p, t("meet.device"), |ui| Self::device_combo(ui, "meet-dev", &mut s.meet_device, &devs, &[]));
            }
            let mics = self.inputs.clone();
            row(ui, p, t("meet.me"), |ui| Self::device_combo(ui, "meet-mic", &mut s.meet_mic, &mics, &[(crate::config::DEV_SAME, "meet.mic_same")]));
            let lives = [("gemini", t("meet.live_gemini").to_string()), ("whisper", t("whisper.engine").to_string()), ("off", t("meet.live_off").to_string())];
            row(ui, p, t("meet.live"), |ui| segmented(ui, p, &mut s.meet_live, &lives, None));
            if s.meet_live == "whisper" && crate::whisper::installed().is_empty() {
                hint(ui, p, t("whisper.none_installed"));
            }
            hint(ui, p, match s.meet_live.as_str() {
                "gemini" => t("meet.live_gemini_hint"),
                "whisper" => t("meet.live_whisper_hint"),
                _ => t("meet.live_off_hint"),
            });
            row(ui, p, "", |ui| ui.checkbox(&mut s.meet_auto, t("meet.auto")));
            if s.meet_auto && s.meet_live != "off" {
                row(ui, p, "", |ui| ui.checkbox(&mut s.meet_retranscribe, t("meet.retranscribe")));
            }
        });
        ui.add_space(4.0);
        row(ui, p, "", |ui| {
            if self.sh.meeting_busy.load(Ordering::Relaxed) {
                ui.label(RichText::new(t("meet.stopping")).font(ui_font(12.5)).color(p.text2));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
            } else if let Some((secs, (a, b))) = rec {
                if button(ui, p, Some(Icon::Stop), t("meet.stop"), 2, 0.0, 30.0).clicked() {
                    self.sh.toggle_meeting();
                }
                ui.label(RichText::new(format!("● {}", fmt_hms(secs))).font(mono(13.0)).color(p.err));
                meter_pair(ui, p, [t("meet.others_short"), t("meet.me_short")], [a, b], 170.0);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            } else if button(ui, p, Some(Icon::Mic), t("meet.start"), 1, 0.0, 30.0).clicked() {
                *self.sh.settings.lock().unwrap() = s.clone();
                self.sh.toggle_meeting();
            }
        });
        if job_running && self.sh.meeting_done.lock().unwrap().is_some() {
            hint(ui, p, t("meet.queued"));
        }
        hint(ui, p, t("meet.hint"));
        ui.add_space(8.0);
    }

    /// «Лише субтитри»: живе розпізнавання без перекладу; джерела ті самі, що для наради.
    fn trn_captions(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        if !section_header(ui, p, "trn-cap", t("cap.h"), false) {
            return;
        }
        ui.add_space(6.0);
        let on = self.sh.captions_on();
        ui.add_enabled_ui(!on, |ui| {
            let who = [("others", t("cap.main").to_string()), ("me", t("cap.mic2").to_string()), ("both", t("cap.both").to_string())];
            row(ui, p, t("cap.who"), |ui| segmented(ui, p, &mut s.cap_source, &who, None));
            hint(ui, p, t("cap.main_hint"));
            row(ui, p, t("cap.lang"), |ui| super::lang_combo_opt(ui, "cap-lang", &mut s.cap_lang, Some(("auto", t("cap.auto")))));
            row(ui, p, t("cap.lang2"), |ui| super::lang_combo_opt(ui, "cap-lang2", &mut s.cap_lang2, Some(("", t("cap.none")))));
            hint(ui, p, t("cap.lang_hint"));
            let eng = [("gemini", t("meet.live_gemini").to_string()), ("whisper", t("whisper.engine").to_string())];
            row(ui, p, t("meet.live"), |ui| segmented(ui, p, &mut s.cap_engine, &eng, None));
            if s.cap_engine == "whisper" && crate::whisper::installed().is_empty() {
                hint(ui, p, t("whisper.none_installed"));
            }
        });
        ui.add_space(4.0);
        row(ui, p, "", |ui| {
            if on {
                if button(ui, p, Some(Icon::Stop), t("cap.stop"), 2, 0.0, 30.0).clicked() {
                    self.sh.toggle_captions();
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
            } else if button(ui, p, Some(Icon::Subtitles), t("cap.start"), 1, 0.0, 30.0).clicked() {
                *self.sh.settings.lock().unwrap() = s.clone();
                self.sh.toggle_captions();
            }
        });
        hint(ui, p, t("cap.hint"));
        ui.add_space(8.0);
    }

    fn trn_whisper(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        if !section_header(ui, p, "trn-whisper", t("whisper.h"), s.trn_engine == "whisper") {
            return;
        }
        ui.add_space(6.0);
        if !crate::whisper::AVAILABLE {
            hint(ui, p, t("whisper.unavailable"));
            ui.add_space(8.0);
            return;
        }
        let busy = self.tool_busy.load(Ordering::Relaxed);
        let installed = crate::whisper::installed();
        let cat = self.wh_catalog.lock().unwrap().clone();
        let remote: Vec<crate::whisper::Model> = match &cat {
            Some(Ok(v)) => v.clone(),
            _ => crate::whisper::fallback_catalog(),
        };
        if let Some(Err(e)) = &cat {
            hint(ui, p, &tf("whisper.catalog_failed", &[e]));
        }
        // встановлені, яких уже немає в переліку, теж показуємо (щоб їх можна було видалити)
        let mut names: Vec<String> = remote.iter().map(|m| m.name.clone()).collect();
        for l in &installed {
            if !names.contains(&l.name) { names.push(l.name.clone()); }
        }
        for name in names {
            let r = remote.iter().find(|m| m.name == name).cloned();
            let l = installed.iter().find(|m| m.name == name).cloned();
            let size = l.as_ref().map(|x| x.size).or(r.as_ref().map(|x| x.size)).unwrap_or(0);
            let upd = matches!((&l, &r), (Some(l), Some(r)) if crate::whisper::has_update(l, r));
            let status = match (&l, upd) {
                (Some(_), true) => t("whisper.st_update"),
                (Some(_), false) => t("whisper.st_installed"),
                (None, _) => t("whisper.st_available"),
            };
            let rec = if name == crate::whisper::DEFAULT_MODEL { format!(" · {}", t("whisper.recommended")) } else { String::new() };
            row(ui, p, &name, |ui| {
                ui.label(RichText::new(format!("{:.0} MB · {status}{rec}", size as f64 / 1e6)).font(mono(11.0))
                    .color(if l.is_some() { p.text2 } else { p.text3 }));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        if l.is_some() && button(ui, p, Some(Icon::Close), t("comp.delete"), 0, 0.0, 24.0).clicked() {
                            let n = name.clone();
                            self.tool_task(move |_| crate::whisper::delete(&n).map(|_| tf("whisper.deleted", &[&n])));
                        }
                        if let Some(m) = r.clone().filter(|_| l.is_none() || upd) {
                            let lbl = if upd { t("comp.update") } else { t("comp.download") };
                            if button(ui, p, Some(Icon::Refresh), lbl, 0, 0.0, 24.0).clicked() {
                                let cancel = self.dl_cancel.clone();
                                cancel.store(false, Ordering::Relaxed);
                                s.trn_whisper_model = m.name.clone();
                                self.tool_task(move |cb| crate::whisper::download(&m, cb, &cancel).map(|_| tf("whisper.downloaded", &[&m.name])));
                            }
                        }
                    });
                });
            });
        }
        ui.add_space(4.0);
        row(ui, p, "", |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if button(ui, p, Some(Icon::Refresh), t("whisper.check"), 0, 0.0, 26.0).clicked() {
                    let cat = self.wh_catalog.clone();
                    self.tool_task(move |_| {
                        let r = crate::whisper::catalog();
                        let msg = match &r {
                            Ok(v) => tf("whisper.catalog_ok", &[&v.len()]),
                            Err(e) => e.clone(),
                        };
                        *cat.lock().unwrap() = Some(r);
                        Ok(msg)
                    });
                }
                if button(ui, p, Some(Icon::Folder), t("whisper.folder"), 0, 0.0, 26.0).clicked() {
                    let d = crate::whisper::models_dir();
                    let _ = std::fs::create_dir_all(&d);
                    let _ = open::that(d);
                }
            });
            if busy && button(ui, p, Some(Icon::Stop), t("trn.cancel"), 0, 0.0, 26.0).clicked() {
                self.dl_cancel.store(true, Ordering::Relaxed);
            }
        });
        let msg = self.tool_msg.lock().unwrap().clone();
        if !msg.is_empty() {
            hint(ui, p, &msg);
        }
        hint(ui, p, t("whisper.hint"));
        ui.add_space(8.0);
    }

    fn trn_maintenance(&mut self, ui: &mut egui::Ui, p: &Pal) {
        if !section_header(ui, p, "trn-maint", t("upd.h"), std::env::var("STRILA_OPEN_ALL").is_ok()) {
            return;
        }
        ui.add_space(6.0);
        let busy = self.tool_busy.load(Ordering::Relaxed);
        row(ui, p, t("upd.version"), |ui| ui.label(RichText::new(crate::update::current()).font(mono(12.0)).color(p.text2)));
        let info = self.upd.lock().unwrap().clone();
        match &info {
            Some(Ok(Some(r))) if crate::update::is_newer(&r.version, crate::update::current()) => {
                row(ui, p, "", |ui| {
                    ui.label(RichText::new(tf("upd.available", &[&r.version])).font(ui_font(12.5)).color(p.ok));
                    if ui.link(t("upd.notes")).clicked() {
                        let _ = open::that(&r.page);
                    }
                });
                if cfg!(windows) {
                    row(ui, p, "", |ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            if button(ui, p, Some(Icon::Export), t("upd.install"), 1, 0.0, 28.0).clicked() {
                                let (r, cancel, ctx) = (r.clone(), self.dl_cancel.clone(), ui.ctx().clone());
                                cancel.store(false, Ordering::Relaxed);
                                self.save();
                                self.tool_task(move |cb| {
                                    let path = crate::update::download(&r, cb, &cancel)?;
                                    crate::update::run_installer(&path)?;
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    Ok(t("upd.installing").into())
                                });
                            }
                        });
                    });
                }
            }
            Some(Ok(_)) => hint(ui, p, &tf("upd.latest", &[&crate::update::current()])),
            Some(Err(e)) => hint(ui, p, &tf("upd.failed", &[e])),
            None => {}
        }
        row(ui, p, "", |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if button(ui, p, Some(Icon::Refresh), t("upd.check"), 0, 0.0, 26.0).clicked() {
                    let upd = self.upd.clone();
                    self.tool_task(move |_| {
                        let r = crate::update::latest();
                        let msg = match &r {
                            Ok(Some(x)) => x.version.clone(),
                            Ok(None) => String::new(),
                            Err(e) => e.clone(),
                        };
                        *upd.lock().unwrap() = Some(r);
                        Ok(msg)
                    });
                }
            });
        });
        hint(ui, p, t("upd.hint"));
        ui.add_space(6.0);
        // видалення всього завантаженого
        let size = crate::update::downloads_size();
        row(ui, p, t("upd.downloads"), |ui| ui.label(RichText::new(format!("{:.0} MB", size as f64 / 1e6)).font(mono(12.0)).color(p.text2)));
        row(ui, p, "", |ui| {
            ui.add_enabled_ui(!busy && size > 0, |ui| {
                if !self.purge_confirm {
                    if button(ui, p, Some(Icon::Close), t("upd.purge"), 0, 0.0, 26.0).clicked() {
                        self.purge_confirm = true;
                    }
                } else {
                    if button(ui, p, Some(Icon::Close), t("upd.purge_confirm"), 2, 0.0, 26.0).clicked() {
                        self.purge_confirm = false;
                        self.tool_task(|_| crate::update::purge_downloads().map(|b| tf("comp.freed", &[&format!("{:.0}", b as f64 / 1e6)])));
                    }
                    if button(ui, p, None, t("btn.cancel"), 0, 0.0, 26.0).clicked() {
                        self.purge_confirm = false;
                    }
                }
            });
        });
        hint(ui, p, t("upd.purge_hint"));
        ui.add_space(8.0);
    }
}

/// Вибір моделі з каталогу (оновлюється без нової версії) і нових моделей API; можна вписати власну назву.
pub(super) fn model_combo(ui: &mut egui::Ui, p: &Pal, id: &str, value: &mut String, kind: &str) {
    let list = crate::catalog::list(kind);
    let (_, note) = crate::catalog::resolve(value);
    let shown = if note.is_some() { format!("{value} ⚠") } else { value.clone() };
    egui::ComboBox::from_id_salt(id).width(210.0).selected_text(shown).show_ui(ui, |ui| {
        ui.set_min_width(300.0);
        ui.add(egui::TextEdit::singleline(value).hint_text(t("cat.custom")).font(mono(12.0)).desired_width(280.0));
        ui.separator();
        for c in &list {
            let price = match crate::catalog::price(&c.id) {
                Some(((i, o), _, _)) => format!("  USD {i}/{o}"),
                None => crate::catalog::per_min(&c.id).map(|m| format!("  {}", tf("vt.per_min", &[&m]))).unwrap_or_default(),
            };
            let label = format!("{}{}{}", c.id, if c.new { format!("  · {}", t("cat.new")) } else { String::new() }, price);
            ui.selectable_value(value, c.id.clone(), RichText::new(label).font(mono(11.5)).color(if c.new { p.accent } else { p.text }))
                .on_hover_text(&c.label);
        }
    });
    if let Some(n) = note {
        ui.label(RichText::new(n).font(ui_font(11.0)).color(p.warn));
    }
}

impl App {
    /// Моделі кожного етапу й оновлення переліку моделей.
    pub(super) fn trn_step_models(&mut self, ui: &mut egui::Ui, p: &Pal, s: &mut Settings) {
        if !section_header(ui, p, "vt-models", t("cat.h"), true) {
            return;
        }
        ui.add_space(6.0);
        if s.trn_engine != "whisper" {
            row(ui, p, t("wf.asr"), |ui| model_combo(ui, p, "m-asr", &mut s.trn_asr_model, "transcribe"));
        }
        row(ui, p, t("wf.glossary"), |ui| model_combo(ui, p, "m-gloss", &mut s.trn_gloss_model, "text"));
        row(ui, p, t("wf.proofread"), |ui| model_combo(ui, p, "m-proof", &mut s.trn_proof_model, "text"));
        if s.trn_translate_engine == "local" {
            row(ui, p, t("wf.translate"), |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.local_llm_model).desired_width(150.0).font(mono(12.0)));
                egui::ComboBox::from_id_salt("m-llm").width(40.0).selected_text("").show_ui(ui, |ui| {
                    for m in crate::catalog::local_models().llm {
                        ui.selectable_value(&mut s.local_llm_model, m.clone(), m);
                    }
                });
            });
        } else {
            row(ui, p, t("wf.translate"), |ui| model_combo(ui, p, "m-tr", &mut s.trn_translate_model, "text"));
        }
        if s.trn_tts_engine != "local" {
            row(ui, p, t("wf.voices"), |ui| model_combo(ui, p, "m-voice", &mut s.trn_voice_model, "text"));
            row(ui, p, t("wf.tts"), |ui| model_combo(ui, p, "m-tts", &mut s.trn_tts_model, "tts"));
        }
        row(ui, p, t("wf.summary"), |ui| model_combo(ui, p, "m-sum", &mut s.trn_text_model, "text"));
        hint(ui, p, t("cat.hint"));
        ui.add_space(4.0);
        let (date, remote, found, api) = crate::catalog::info();
        let api = chrono::DateTime::parse_from_rfc3339(&api).map(|d| d.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string()).unwrap_or_else(|_| t("cat.never").into());
        let date = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").map(|d| d.format("%d.%m.%Y").to_string()).unwrap_or(date);
        hint(ui, p, &tf("cat.info", &[&date, &if remote { t("cat.remote") } else { t("cat.builtin") }, &found, &api]));
        ui.horizontal(|ui| {
            let busy = self.tool_busy.load(Ordering::Relaxed);
            if ui.add_enabled(!busy, egui::Button::new(t("cat.refresh"))).clicked() {
                let key = self.sh.secrets.get(crate::secrets::GEMINI_KEY);
                self.tool_task(move |_| {
                    let r = crate::catalog::refresh_remote();
                    let a = if key.trim().is_empty() { Err(t("trn.no_key").to_string()) } else { crate::catalog::refresh_api(&key) };
                    Ok(tf("cat.refreshed", &[
                        &r.map(|d| d.to_string()).unwrap_or_else(|e| format!("— ({e})")),
                        &a.map(|n| n.to_string()).unwrap_or_else(|e| format!("— ({e})")),
                    ]))
                });
            }
            ui.checkbox(&mut s.models_auto_refresh, t("cat.auto"));
        });
        let msg = self.tool_msg.lock().unwrap().clone();
        if !msg.is_empty() {
            hint(ui, p, &msg);
        }
        ui.add_space(8.0);
    }
}

fn per_min_text(now: f64, next: f64, change: &Option<String>) -> String {
    match change {
        Some(d) if (next - now).abs() > 1e-6 => tf("vt.per_min_change", &[&format!("{now:.3}"), d, &format!("{next:.3}")]),
        _ => tf("vt.per_min", &[&format!("{now:.3}")]),
    }
}

/// Пошук незавершеного завдання не частіше ніж раз на 3 с (сторінка малюється багато разів на секунду).
/// Дія з блоку етапу.
enum WfAction {
    Restart(String),
    Log(String),
}

fn unfinished_cached(root: &std::path::Path, key: &str) -> Option<(std::path::PathBuf, String)> {
    use std::sync::Mutex;
    type Hit = Option<(std::path::PathBuf, String)>;
    static CACHE: Mutex<Option<(std::time::Instant, String, Hit)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    let id = format!("{}|{key}", root.display());
    if let Some((t, k, v)) = c.as_ref() {
        if *k == id && t.elapsed() < std::time::Duration::from_secs(3) {
            return v.clone();
        }
    }
    let v = crate::transcribe::find_unfinished(root, key).map(|(d, m)| (d, if m.title.is_empty() { m.url } else { m.title }));
    *c = Some((std::time::Instant::now(), id, v.clone()));
    v
}
