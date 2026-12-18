//! «Написати й озвучити»: візуалізація того, що звучить, і плаваючий віджет поверх усіх вікон.
//! Віджет працює й тоді, коли головне вікно згорнуте: набрали текст, Enter, і голос іде в мікрофон.

use super::state::{Shared, SPEAK_ID};
use super::widgets::*;
use crate::config::{Settings, DEV_DEFAULT, DEV_NONE, DEV_SAME};
use crate::i18n::{t, tf};
use crate::speak::State;
use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Key, Modifiers, Pos2, Rect, Sense, Stroke, Vec2, ViewportBuilder, ViewportCommand, ViewportId};
use std::sync::Arc;
use std::time::Duration;

/// Знімок налаштувань для черги: ключ, пристрої, голос, переклад. `listen_only`: лише в навушники.
pub fn speak_opts(sh: &Shared, s: &Settings, listen_only: bool) -> Result<crate::speak::Opts, String> {
    let key = sh.secrets.get(crate::secrets::GEMINI_KEY);
    if key.trim().is_empty() {
        return Err(t("spk.need_key").into());
    }
    let headphones = if s.output_device == DEV_NONE || s.output_device == DEV_SAME { DEV_DEFAULT.to_string() } else { s.output_device.clone() };
    let mut devices = vec![];
    if listen_only {
        devices.push(headphones);
    } else {
        if s.spk_vmic {
            let outs = crate::audio::list_output_devices();
            let dev = if s.vmic_device.trim().is_empty() { crate::audio::find_virtual_cable(&outs) } else { Some(s.vmic_device.clone()) };
            match dev {
                Some(d) => devices.push(d),
                None => return Err(t("vmic.no_cable").into()),
            }
        }
        if s.spk_headphones && !devices.contains(&headphones) {
            devices.push(headphones);
        }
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
        listen_only,
    })
}

/// Поставити текст у чергу й написати про це в рядку стану.
pub fn say(sh: &Shared, s: &Settings, text: &str, listen_only: bool) -> bool {
    match speak_opts(sh, s, listen_only) {
        Ok(o) => {
            let n = sh.speaker.say(text, o);
            sh.status(tf(if listen_only { "spk.queued_listen" } else { "spk.queued" }, &[&n]), crate::gemini::Level::Ok);
            true
        }
        Err(e) => {
            sh.status(e, crate::gemini::Level::Warn);
            false
        }
    }
}

/// Візуалізація: хвиля гучності блоку, що звучить (прозвучала частина яскравіша), і його текст,
/// підсвічений по мірі звучання. Коли тихо: стан черги.
pub fn speak_viz(ui: &mut egui::Ui, p: &Pal, sh: &Shared, height: f32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, p.surface);
    // угорі хвиля (праворуч мітка, куди йде звук), під нею до двох рядків тексту
    let wave = Rect::from_min_max(rect.min + Vec2::new(8.0, 6.0), Pos2::new(rect.max.x - 96.0, rect.min.y + 32.0));
    let text_pos = Pos2::new(rect.min.x + 8.0, rect.min.y + 38.0);
    let waiting = sh.speaker.waiting();
    match sh.speaker.now_playing() {
        Some((b, k)) => {
            // хвиля: стовпчики по обвідній, прозвучала частина кольором акценту
            let bars = ((wave.width() / 4.0) as usize).max(8);
            let env = &b.env;
            for i in 0..bars {
                let a = if env.is_empty() { 0.3 } else { env[(i * env.len() / bars).min(env.len() - 1)] };
                let x = wave.min.x + (i as f32 + 0.5) * wave.width() / bars as f32;
                let h = (a * wave.height()).max(2.0);
                let played = (i as f32 + 0.5) / bars as f32 <= k;
                let col = if played { if b.listen_only { p.warn } else { p.accent } } else { p.text3.gamma_multiply(0.6) };
                painter.line_segment([Pos2::new(x, wave.center().y - h / 2.0), Pos2::new(x, wave.center().y + h / 2.0)], Stroke::new(2.2_f32, col));
            }
            // текст: прозвучала частина яскрава (за часом, приблизно по знаках)
            let txt = if b.spoken.is_empty() { &b.text } else { &b.spoken };
            let n = txt.chars().count();
            let cut = ((k * n as f32).round() as usize).min(n);
            let byte = txt.char_indices().nth(cut).map(|(i, _)| i).unwrap_or(txt.len());
            let mut job = LayoutJob::default();
            job.wrap.max_width = rect.width() - 16.0;
            job.wrap.max_rows = 2;
            let font = ui_font(13.0);
            job.append(&txt[..byte], 0.0, TextFormat { font_id: font.clone(), color: p.text, ..Default::default() });
            job.append(&txt[byte..], 0.0, TextFormat { font_id: font, color: p.text3, ..Default::default() });
            // довгий блок: показуємо вікно навколо поточного місця
            let g = ui.fonts(|f| f.layout_job(job));
            painter.galley(text_pos, g, p.text);
            let tag = if b.listen_only { t("spk.viz_listen") } else { t("spk.viz_mic") };
            painter.text(Pos2::new(rect.max.x - 8.0, wave.center().y), Align2::RIGHT_CENTER,
                         if waiting > 0 { format!("{tag} · +{waiting}") } else { tag.to_string() }, mono(10.5),
                         if b.listen_only { p.warn } else { p.accent });
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        }
        None => {
            painter.line_segment([Pos2::new(wave.min.x, wave.center().y), Pos2::new(wave.max.x, wave.center().y)], Stroke::new(1.0_f32, p.border));
            let busy = sh.speaker.busy();
            let msg = if busy {
                // що саме зараз готується
                let st = sh.speaker.blocks.lock().unwrap().iter().rev()
                    .find(|b| matches!(b.state, State::Translating | State::Synth)).map(|b| b.state.clone());
                match st {
                    Some(State::Translating) => t("spk.viz_translating").to_string(),
                    _ => t("spk.viz_synth").to_string(),
                }
            } else {
                t("spk.viz_idle").to_string()
            };
            painter.text(text_pos, Align2::LEFT_TOP, msg, ui_font(12.5), if busy { p.text2 } else { p.text3 });
            if busy {
                // бігунець, поки голос готується
                let ph = (ui.input(|i| i.time) * 1.6).fract() as f32;
                let x = wave.min.x + ph * wave.width();
                painter.circle_filled(Pos2::new(x, wave.center().y), 3.0, p.accent);
                ui.ctx().request_repaint_after(Duration::from_millis(40));
            }
        }
    }
}

// ================================================================== плаваючий віджет
pub fn show_speak_widget(ctx: &egui::Context, shared: Arc<Shared>) {
    let builder = ViewportBuilder::default()
        .with_title("STRILA · speak")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_inner_size([420.0, 220.0]);
    ctx.show_viewport_deferred(ViewportId::from_hash_of(SPEAK_ID), builder, move |ctx, _class| {
        widget_frame(ctx, &shared);
    });
}

fn widget_frame(ctx: &egui::Context, sh: &Arc<Shared>) {
    let mut s = sh.settings.lock().unwrap().clone();
    let before = s.clone();
    {
        let c = ctx.clone();
        sh.speaker.set_on_change(Box::new(move || { c.request_repaint(); c.request_repaint_of(ViewportId::ROOT); }));
    }
    let p = Pal::new(s.dark_theme);
    let mut measured = Vec2::ZERO;
    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
        let frame = egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0_f32, p.border)).inner_margin(egui::Margin::same(8));
        let r = frame.show(ui, |ui| {
            ui.set_width(404.0);
            // ---------- заголовок: ручка, назва, навушники, головне вікно, закрити
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (hr, h) = ui.allocate_exact_size(Vec2::new(16.0, 26.0), Sense::click_and_drag());
                paint_icon(ui.painter(), Rect::from_center_size(hr.center(), Vec2::splat(16.0)), Icon::Grip, if h.hovered() { p.text } else { p.text3 });
                if h.drag_started() { ctx.send_viewport_cmd(ViewportCommand::StartDrag); }
                let (tr, tresp) = ui.allocate_exact_size(Vec2::new(150.0, 26.0), Sense::click_and_drag());
                ui.painter().text(tr.left_center(), Align2::LEFT_CENTER, t("nav.speak"), semibold(13.0), p.text);
                if tresp.drag_started() { ctx.send_viewport_cmd(ViewportCommand::StartDrag); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, &p, Icon::Close, 26.0, false, t("spk.float_close")).clicked() {
                        s.spk_floating = false;
                    }
                    if icon_button(ui, &p, Icon::External, 26.0, false, t("panel.open_main")).clicked() {
                        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
                    }
                    if icon_button(ui, &p, Icon::Headphones, 26.0, s.spk_headphones, t("spk.hear_tip")).clicked() {
                        s.spk_headphones = !s.spk_headphones;
                    }
                    if icon_button(ui, &p, if s.spk_vmic { Icon::Mic } else { Icon::MicOff }, 26.0, s.spk_vmic, t("spk.vmic")).clicked() {
                        s.spk_vmic = !s.spk_vmic;
                    }
                });
            });
            ui.add_space(4.0);
            speak_viz(ui, &p, sh, 76.0);
            ui.add_space(6.0);
            // ---------- текст: Enter озвучує, Shift+Enter новий рядок
            let id = egui::Id::new("spk-float-text");
            let mut text: String = ui.data_mut(|d| d.get_temp(id).unwrap_or_default());
            let focused = ui.memory(|m| m.has_focus(id));
            let enter = focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            let listen_key = focused && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter));
            let r = ui.add(egui::TextEdit::multiline(&mut text).id(id).hint_text(t("spk.float_ph")).desired_rows(2)
                .desired_width(f32::INFINITY).font(egui::FontId::proportional(15.0)));
            if ctx.cumulative_pass_nr() < 2 { r.request_focus(); }
            let mut go: Option<(String, bool)> = None;
            if enter { go = Some((text.trim().to_string(), false)); }
            if listen_key { go = Some((text.trim().to_string(), true)); }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if button(ui, &p, Some(Icon::Speaker), t("spk.say"), 1, 0.0, 28.0).on_hover_text("Enter").clicked() {
                    go = Some((text.trim().to_string(), false));
                }
                if button(ui, &p, Some(Icon::Headphones), t("spk.listen"), 0, 0.0, 28.0).on_hover_text(t("spk.listen_tip")).clicked() {
                    go = Some((text.trim().to_string(), true));
                }
                if button(ui, &p, Some(Icon::Stop), t("spk.stop"), 0, 0.0, 28.0).clicked() {
                    sh.speaker.stop();
                }
                // повтор останнього, що прозвучало
                let last = sh.speaker.blocks.lock().unwrap().iter().rev().find(|b| b.pcm.is_some() && b.state == State::Done).map(|b| b.id);
                if let Some(id) = last {
                    if icon_button(ui, &p, Icon::Refresh, 28.0, false, t("spk.replay_tip")).clicked() {
                        if let Ok(o) = speak_opts(sh, &s, false) { sh.speaker.replay(id, o); }
                    }
                }
            });
            // ---------- швидкі фрази
            if !s.spk_quick.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                    for q in s.spk_quick.iter().take(10) {
                        let short: String = if q.chars().count() > 28 { format!("{}…", q.chars().take(27).collect::<String>()) } else { q.clone() };
                        let r = ui.add(egui::Button::new(egui::RichText::new(short).font(ui_font(12.0))).small()).on_hover_text(q);
                        if r.clicked() { go = Some((q.clone(), false)); }
                        if r.secondary_clicked() { go = Some((q.clone(), true)); }
                    }
                });
            }
            if let Some((txt, listen)) = go.filter(|(x, _)| !x.is_empty()) {
                if say(sh, &s, &txt, listen) && txt == text.trim() { text.clear(); }
                r.request_focus();
            }
            ui.data_mut(|d| d.insert_temp(id, text));
        });
        measured = r.response.rect.size();
    });
    let info = ctx.input(|i| i.viewport().clone());
    if info.inner_rect.is_some() && measured.x > 10.0 {
        let key = egui::Id::new("strila-speak-size");
        let last: Option<Vec2> = ctx.data(|d| d.get_temp(key));
        if last.map_or(true, |l| (l - measured).length() > 1.0) {
            ctx.data_mut(|d| d.insert_temp(key, measured));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(measured));
        }
    }
    if let Some(outer) = info.outer_rect {
        let monitor = info.monitor_size.unwrap_or(Vec2::new(1920.0, 1080.0));
        if s.spk_float_x < 0.0 || s.spk_float_y < 0.0 {
            s.spk_float_x = (monitor.x - measured.x - 30.0).max(0.0);
            s.spk_float_y = (monitor.y - measured.y - 90.0).max(0.0);
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(s.spk_float_x, s.spk_float_y)));
        } else if ctx.input(|i| i.pointer.any_released()) {
            s.spk_float_x = outer.min.x;
            s.spk_float_y = outer.min.y;
        } else if !ctx.input(|i| i.pointer.primary_down()) && (outer.min - Pos2::new(s.spk_float_x, s.spk_float_y)).length() > 2.0
            && ctx.cumulative_pass_nr() < 3 {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(s.spk_float_x, s.spk_float_y)));
        }
    }
    // зміни з віджета: лише ті поля, які він міняє (головне вікно могло змінити інші)
    if s.spk_floating != before.spk_floating || s.spk_headphones != before.spk_headphones || s.spk_vmic != before.spk_vmic
        || s.spk_float_x != before.spk_float_x || s.spk_float_y != before.spk_float_y {
        let mut g = sh.settings.lock().unwrap();
        g.spk_floating = s.spk_floating;
        g.spk_headphones = s.spk_headphones;
        g.spk_vmic = s.spk_vmic;
        g.spk_float_x = s.spk_float_x;
        g.spk_float_y = s.spk_float_y;
        drop(g);
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}
