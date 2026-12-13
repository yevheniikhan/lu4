//! Сторінка «Транскрипція»: файл, посилання або діалог → текст → вичитка → підсумки.

use super::widgets::*;
use super::App;
use crate::config::Settings;
use crate::i18n::{t, tf};
use crate::tools::{self, Tool};
use crate::transcribe::{JobSpec, Source};
use egui::RichText;
use std::sync::atomic::Ordering;

const VOICES: &[&str] = &["Charon", "Kore", "Iapetus", "Erinome", "Schedar", "Despina", "Rasalgethi", "Sadaltager", "Orus", "Alnilam",
                          "Algieba", "Achird", "Umbriel", "Zubenelgenubi", "Gacrux", "Sulafat", "Vindemiatrix", "Achernar", "Aoede",
                          "Callirrhoe", "Autonoe", "Leda", "Zephyr", "Puck", "Fenrir", "Enceladus", "Algenib", "Laomedeia",
                          "Pulcherrima", "Sadachbia"];

const MEDIA_EXT: &[&str] = &["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "wma", "amr", "webm", "mp4", "mkv", "mov",
                             "avi", "wmv", "m4v", "mpg", "mpeg", "3gp", "ts", "mts"];

impl App {
    pub(super) fn page_transcribe(&mut self, ui: &mut egui::Ui, p: &Pal) {
        let mut s = self.sh.settings.lock().unwrap().clone();
        let running = self.trn_job.state.lock().unwrap().running;
        if running {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
        ui.add_enabled_ui(!running, |ui| {
            self.trn_source(ui, p, &mut s);
            self.trn_options(ui, p, &mut s);
            self.trn_dub(ui, p, &mut s);
            self.trn_glossary(ui, p, &mut s);
            self.trn_tools(ui, p);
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
            let langs = [("auto", t("trn.lang_auto").to_string()), ("uk", "UK".to_string()), ("en", "EN".to_string()), ("uk,en", "UK + EN".to_string())];
            row(ui, p, t("trn.lang"), |ui| segmented(ui, p, &mut s.trn_language, &langs, None));
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_timestamps, t("trn.timestamps")));
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_diarization, t("trn.diarization")));
            row(ui, p, "", |ui| ui.add_enabled(!s.trn_timestamps && !s.trn_diarization, egui::Checkbox::new(&mut s.trn_smart, t("trn.smart"))));
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_use_glossary, t("trn.use_glossary")));
            hint(ui, p, t("trn.asr_hint"));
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
                egui::ComboBox::from_id_salt("trn-model").width(170.0).selected_text(&s.trn_text_model).show_ui(ui, |ui| {
                    for m in crate::genai::TEXT_MODELS {
                        ui.selectable_value(&mut s.trn_text_model, m.to_string(), *m);
                    }
                });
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
                egui::ComboBox::from_id_salt("trn-tgt").width(110.0).selected_text(s.trn_target_lang.to_uppercase()).show_ui(ui, |ui| {
                    for l in super::LANGS {
                        ui.selectable_value(&mut s.trn_target_lang, l.to_string(), l.to_uppercase());
                    }
                });
            });
            row(ui, p, "", |ui| ui.checkbox(&mut s.trn_review, t("trn.review")));
            hint(ui, p, t("trn.translate_hint"));
        }
        if s.trn_dub && media {
            ui.add_space(4.0);
            row(ui, p, t("trn.tts_model"), |ui| {
                egui::ComboBox::from_id_salt("trn-tts").width(190.0).selected_text(&s.trn_tts_model).show_ui(ui, |ui| {
                    for m in crate::genai::TTS_MODELS {
                        ui.selectable_value(&mut s.trn_tts_model, m.to_string(), *m);
                    }
                });
            });
            row(ui, p, t("trn.voice"), |ui| {
                egui::ComboBox::from_id_salt("trn-voice").width(150.0).selected_text(&s.trn_tts_voice).show_ui(ui, |ui| {
                    for v in VOICES {
                        ui.selectable_value(&mut s.trn_tts_voice, v.to_string(), *v);
                    }
                });
            });
            row(ui, p, t("trn.speaker_voices"), |ui| ui.add(egui::TextEdit::singleline(&mut s.trn_speaker_voices).desired_width(ui.available_width())));
            hint(ui, p, t("trn.speaker_voices_hint"));
            row(ui, p, t("trn.style"), |ui| ui.add(egui::TextEdit::singleline(&mut s.trn_tts_style).desired_width(ui.available_width())));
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

    fn trn_spec(&self, s: &Settings) -> Result<JobSpec, String> {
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
        })
    }

    fn trn_run(&mut self, ui: &mut egui::Ui, p: &Pal, s: &Settings, running: bool) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if running {
                if button(ui, p, Some(Icon::Stop), t("trn.cancel"), 0, 0.0, 30.0).clicked() {
                    self.trn_job.cancel.store(true, Ordering::Relaxed);
                }
            } else if button(ui, p, Some(Icon::Play), t("trn.start"), 1, 0.0, 30.0).clicked() {
                match self.trn_spec(s) {
                    Ok(spec) => {
                        let key = self.sh.secrets.get(crate::secrets::GEMINI_KEY);
                        self.trn_job.start(spec, key);
                    }
                    Err(e) => self.trn_job.state.lock().unwrap().error = Some(e),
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
