//! Вікно субтитрів і плаваюча панель (окремі вікна, завжди поверх; працюють і при згорнутому головному вікні).
use super::fonts::family_for;
use super::state::{Shared, OVERLAY_ID, PANEL_ID, SPEAK_ID};
use crate::config::{parse_hex, Settings};
use crate::i18n::t;
use egui::text::{LayoutJob, TextFormat};
use super::widgets::*;
use egui::{Align, Align2, Color32, Stroke, FontId, Galley, Pos2, Rect, Sense, Vec2, ViewportBuilder, ViewportCommand, ViewportId};
use std::sync::Arc;
use std::time::{Duration, Instant};


/// Надсилає команду вікну лише тоді, коли бажане значення змінилося від попереднього надісланого.
/// Порівнювати з фактичним розміром/позицією не можна: Windows округлює їх (DPI) або обмежує краєм екрана,
/// і тоді команди йдуть щокадру, а інтерфейс підвисає.
fn send_if_changed(ctx: &egui::Context, key: &'static str, value: Vec2, cmd: ViewportCommand) {
    let id = egui::Id::new(("strila-last-cmd", key));
    let last: Option<Vec2> = ctx.data(|d| d.get_temp(id));
    if last.map_or(true, |l| (l - value).length() > 1.0) {
        ctx.data_mut(|d| d.insert_temp(id, value));
        ctx.send_viewport_cmd(cmd);
    }
}

fn remember_sent(ctx: &egui::Context, key: &'static str, value: Vec2) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(("strila-last-cmd", key)), value));
}

/// Захист від зайвого порожнього вікна «egui window». Якщо eframe створив вікно, якого програма не
/// показувала, просимо головне вікно перемалюватися: його кадр прибирає такі вікна. Подію записуємо в журнал.
pub fn guard_stray_windows(ctx: &egui::Context, overlay_on: bool, panel_on: bool, speak_on: bool) {
    let mut known = vec![ViewportId::ROOT];
    if overlay_on { known.push(ViewportId::from_hash_of(OVERLAY_ID)); }
    if panel_on { known.push(ViewportId::from_hash_of(PANEL_ID)); }
    if speak_on { known.push(ViewportId::from_hash_of(SPEAK_ID)); }
    let strays: Vec<(ViewportId, Option<String>)> = ctx.input(|i| {
        i.raw.viewports.iter().filter(|(id, _)| !known.contains(id)).map(|(id, v)| (*id, v.title.clone())).collect()
    });
    if strays.is_empty() {
        return;
    }
    let key = egui::Id::new("strila-stray-logged");
    let logged: usize = ctx.data(|d| d.get_temp(key)).unwrap_or(0);
    if logged < 20 {
        log::warn!("Зайве вікно egui (буде прибране): {strays:?}; поточне вікно {:?}", ctx.viewport_id());
        ctx.data_mut(|d| d.insert_temp(key, logged + 1));
    }
    ctx.request_repaint_of(ViewportId::ROOT);
}

fn rgba(hex: &str, a: f32) -> Color32 {
    let c = parse_hex(hex);
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], (a.clamp(0.0, 1.0) * 255.0) as u8)
}

fn mix(a: Color32, b: Color32, k: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k) as u8;
    Color32::from_rgba_unmultiplied(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()), a.a())
}

struct Block {
    galley: Arc<Galley>,
}

fn make_job(items: &[(String, bool)], font: &FontId, colour: Color32, dim: Color32, width: f32, halign: Align, spacing: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    job.halign = halign;
    for (i, (text, partial)) in items.iter().enumerate() {
        let fmt = TextFormat {
            font_id: font.clone(),
            color: if *partial { dim } else { colour },
            line_height: Some(font.size * 1.22 + spacing),
            ..Default::default()
        };
        let t = if i + 1 < items.len() { format!("{text}\n") } else { text.clone() };
        job.append(&t, 0.0, fmt);
    }
    job
}

/// Останні рядки, що вміщаються у max_rows візуальних рядків (найновіше знизу).
fn fit(ctx: &egui::Context, items: Vec<(String, bool)>, font: &FontId, colour: Color32, dim: Color32, width: f32,
       halign: Align, spacing: f32, max_rows: usize) -> Option<Arc<Galley>> {
    if items.is_empty() {
        return None;
    }
    let lay = |it: &[(String, bool)]| ctx.fonts(|f| f.layout_job(make_job(it, font, colour, dim, width, halign, spacing)));
    let mut start = items.len() - 1;
    let mut best = lay(&items[start..]);
    if best.rows.len() > max_rows {
        // одна довга фраза: обрізаємо початок по словах
        let (text, partial) = items[start].clone();
        let words: Vec<&str> = text.split_whitespace().collect();
        let (mut lo, mut hi) = (0usize, words.len().saturating_sub(1));
        while lo < hi {
            let mid = (lo + hi) / 2;
            let g = lay(&[(format!("… {}", words[mid..].join(" ")), partial)]);
            if g.rows.len() <= max_rows { hi = mid } else { lo = mid + 1 }
        }
        return Some(lay(&[(if lo == 0 { text } else { format!("… {}", words[lo..].join(" ")) }, partial)]));
    }
    while start > 0 {
        let g = lay(&items[start - 1..]);
        if g.rows.len() > max_rows {
            break;
        }
        start -= 1;
        best = g;
    }
    Some(best)
}

fn layout(ctx: &egui::Context, s: &Settings, fonts: &[String], lines: &[Vec<String>; 2], partial: &[String; 2], captions: bool) -> (Vec<Block>, f32) {
    let pad = s.overlay_padding.max(0.0);
    let r = s.overlay_outline_px.clamp(0.0, 8.0);
    let width = (s.overlay_width - 2.0 * pad - 2.0 * r - 4.0).max(100.0);
    let halign = match s.overlay_align.as_str() { "left" => Align::LEFT, "right" => Align::RIGHT, _ => Align::Center };
    let main_font = FontId::new(s.overlay_font_size, family_for(fonts, &s.overlay_font, s.overlay_bold));
    let src_font = FontId::new((s.overlay_font_size * s.overlay_source_scale).max(10.0), family_for(fonts, &s.overlay_font, false));
    let bg = if s.overlay_bg_alpha < 0.05 { Color32::BLACK } else { rgba(&s.overlay_bg, 1.0) };
    let fg = rgba(&s.overlay_fg, s.overlay_text_alpha);
    let sfg = rgba(&s.overlay_source_fg, s.overlay_text_alpha);
    let n = s.overlay_lines.max(1) as usize;
    let items = |i: usize| -> Vec<(String, bool)> {
        let mut v: Vec<(String, bool)> = lines[i].iter().rev().take(n).rev().map(|x| (x.clone(), false)).collect();
        if s.overlay_show_partial && !partial[i].is_empty() {
            v.push((partial[i].clone(), true));
        }
        v
    };
    let mut order: Vec<(usize, FontId, Color32)> = vec![(1, main_font.clone(), fg)];
    if captions {
        // лише субтитри: перекладу немає; співрозмовники основним шрифтом, мої слова (якщо є) другим кольором нижче
        order = vec![(0, main_font, fg), (1, src_font, sfg)];
    } else if s.overlay_show_source {
        let b = (0, src_font, sfg);
        if s.overlay_source_pos == "below" { order.push(b) } else { order.insert(0, b) }
    }
    let mut blocks = Vec::new();
    let mut h = pad * 2.0;
    for (i, font, colour) in order {
        let dim = if s.overlay_partial_dim { mix(colour, bg, 0.42) } else { colour };
        if let Some(g) = fit(ctx, items(i), &font, colour, dim, width, halign, s.overlay_line_spacing, n) {
            h += g.size().y + 4.0;
            blocks.push(Block { galley: g });
        }
    }
    if blocks.is_empty() {
        h += s.overlay_font_size * 0.6;
    }
    (blocks, h.ceil())
}

/// Показ вікна субтитрів (викликати щокадру з головного вікна).
pub fn show_overlay(ctx: &egui::Context, shared: Arc<Shared>, fonts: Arc<Vec<String>>) {
    let (width, click_through) = {
        let s = shared.settings.lock().unwrap();
        (s.overlay_width, s.overlay_click_through)
    };
    let builder = ViewportBuilder::default()
        .with_title("STRILA · subtitles")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_mouse_passthrough(click_through)
        .with_inner_size([width, 120.0]);
    ctx.show_viewport_deferred(ViewportId::from_hash_of(OVERLAY_ID), builder, move |ctx, _class| {
        overlay_frame(ctx, &shared, &fonts);
    });
}

fn overlay_frame(ctx: &egui::Context, shared: &Arc<Shared>, fonts: &[String]) {
    {
        let g = shared.settings.lock().unwrap();
        let (o, p, k) = (g.overlay_enabled, g.floating_enabled, g.spk_floating);
        drop(g);
        guard_stray_windows(ctx, o, p, k);
    }
    let s = shared.settings.lock().unwrap().clone();
    let (lines, partial, captions) = {
        let mut live = shared.live.lock().unwrap();
        if s.overlay_clear_after_s > 0.0 && live.ov_last_update.elapsed().as_secs_f32() > s.overlay_clear_after_s {
            for i in 0..2 {
                live.ov_lines[i].clear();
                live.ov_partial[i].clear();
            }
        }
        if live.sub_mode != "live" {
            // блоками: на екрані цілий блок, поки його встигнуть прочитати; незакінчене речення після паузи
            // в мовленні віддається як є; проміжний текст не показується, щоб нічого не стрибало
            let now = Instant::now();
            let cfg = live.cue_cfg.clone();
            let mut cue: [Vec<String>; 2] = [vec![], vec![]];
            for i in 0..2 {
                if live.pacer[i].has_tail() && live.cue_last_push[i].elapsed().as_secs_f32() > 2.5 {
                    live.pacer[i].flush(&cfg);
                }
                if let Some(c) = live.pacer[i].tick(now, &cfg) { cue[i].push(c); }
            }
            (cue, [String::new(), String::new()], live.captions)
        } else {
            ([live.ov_lines[0].iter().cloned().collect::<Vec<_>>(), live.ov_lines[1].iter().cloned().collect::<Vec<_>>()],
             live.ov_partial.clone(), live.captions)
        }
    };
    // блок має щонайменше два рядки
    let s = if s.overlay_mode != "live" && s.overlay_lines < 2 { let mut x = s; x.overlay_lines = 2; x } else { s };
    // Вікно субтитрів оновлює себе саме (чужі запити на перемальовування можуть створити зайве вікно egui).
    if shared.live.lock().map(|l| l.running || l.starting || l.meeting_live).unwrap_or(false) {
        ctx.request_repaint_after(Duration::from_millis(80));
    } else {
        ctx.request_repaint_after(Duration::from_millis(500));
    }
    let (blocks, height) = layout(ctx, &s, fonts, &lines, &partial, captions);
    let width = s.overlay_width;
    let info = ctx.input(|i| i.viewport().clone());
    let monitor = info.monitor_size.unwrap_or(Vec2::new(1920.0, 1080.0));
    let pointer_down = ctx.input(|i| i.pointer.primary_down());

    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, height));
        let painter = ui.painter();
        let pad = s.overlay_padding;
        let r = s.overlay_outline_px.clamp(0.0, 8.0);
        if s.overlay_bg_alpha > 0.0 {
            painter.rect_filled(rect, 0.0, rgba(&s.overlay_bg, s.overlay_bg_alpha));
        }
        let x = match s.overlay_align.as_str() {
            "left" => rect.left() + pad + r,
            "right" => rect.right() - pad - r,
            _ => rect.center().x,
        };
        let mut y = rect.top() + pad;
        let outline = rgba(&s.overlay_outline_fg, s.overlay_text_alpha);
        for b in &blocks {
            let pos = Pos2::new(x, y);
            if s.overlay_shadow {
                let off = (r + 1.5).max(2.0);
                painter.galley_with_override_text_color(pos + Vec2::splat(off), b.galley.clone(),
                                                        Color32::from_rgba_unmultiplied(0, 0, 0, 170));
            }
            if r > 0.0 {
                let steps = if r <= 1.5 { 8 } else { 16 };
                for k in 0..steps {
                    let a = std::f32::consts::TAU * k as f32 / steps as f32;
                    painter.galley_with_override_text_color(pos + Vec2::new(r * a.cos(), r * a.sin()), b.galley.clone(), outline);
                }
            }
            painter.galley(pos, b.galley.clone(), Color32::WHITE);
            y += b.galley.size().y + 4.0;
        }
        // взаємодія
        let resp = ui.interact(rect, ui.id().with("overlay"), Sense::click_and_drag());
        if resp.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if resp.double_clicked() {
            let mut g = shared.settings.lock().unwrap();
            g.overlay_show_source = !g.overlay_show_source;
        }
        if resp.hovered() {
            let dy = ctx.input(|i| i.raw_scroll_delta.y);
            if dy.abs() > 0.5 {
                let mut g = shared.settings.lock().unwrap();
                g.overlay_font_size = (g.overlay_font_size + dy.signum() * 2.0).clamp(10.0, 120.0);
            }
        }
        resp.context_menu(|ui| {
            let mut g = shared.settings.lock().unwrap();
            if ui.button(t("sub.bigger")).clicked() { g.overlay_font_size = (g.overlay_font_size + 2.0).min(120.0); }
            if ui.button(t("sub.smaller")).clicked() { g.overlay_font_size = (g.overlay_font_size - 2.0).max(10.0); }
            if ui.button(t("sub.wider")).clicked() { g.overlay_width = (g.overlay_width + 100.0).min(5000.0); }
            if ui.button(t("sub.narrower")).clicked() { g.overlay_width = (g.overlay_width - 100.0).max(300.0); }
            if ui.button(t("sub.toggle_source")).clicked() { g.overlay_show_source = !g.overlay_show_source; }
            let mut mic = g.parallel_reverse;
            if ui.checkbox(&mut mic, format!("{} · F7", t("tog.mic"))).clicked() {
                drop(g);
                shared.toggle_mic_reply();
                ui.close_menu();
                return;
            }
            ui.menu_button(t("sub.style"), |ui| {
                for p in crate::config::PRESETS {
                    let name = if crate::i18n::lang() == crate::i18n::Lang::En { p.name_en } else { p.name_uk };
                    if ui.button(name).clicked() { g.apply_preset(p); ui.close_menu(); }
                }
            });
            ui.menu_button(t("sub.align"), |ui| {
                for (v, k) in [("left", "sub.left"), ("center", "sub.center"), ("right", "sub.right")] {
                    if ui.button(t(k)).clicked() { g.overlay_align = v.into(); ui.close_menu(); }
                }
            });
            ui.menu_button(t("sub.position"), |ui| {
                for (k, where_) in [("sub.bottom", 0), ("sub.top", 1), ("sub.middle", 2)] {
                    if ui.button(t(k)).clicked() {
                        place_preset(&mut g, monitor, where_);
                        ui.close_menu();
                    }
                }
            });
            ui.separator();
            if ui.button(t("sub.clear")).clicked() {
                drop(g);
                shared.live.lock().unwrap().clear_text();
                ui.close_menu();
                return;
            }
            if ui.button(t("sub.hide")).clicked() { g.overlay_enabled = false; ui.close_menu(); }
        });
    });

    // синхронізація розміру й позиції (нижній край зафіксований)
    if let Some(outer) = info.outer_rect {
        let mut g = shared.settings.lock().unwrap();
        if !pointer_down && (ctx.input(|i| i.pointer.any_released())) {
            // після перетягування запам'ятовуємо нову позицію
            g.overlay_x = outer.min.x;
            g.overlay_y = outer.min.y + outer.height();
            remember_sent(ctx, "ov-pos", outer.min.to_vec2());
        }
        if g.overlay_x < 0.0 || g.overlay_y < 0.0 {
            g.overlay_x = ((monitor.x - width) / 2.0).max(0.0);
            g.overlay_y = monitor.y - 90.0;
        }
        let want = Pos2::new(g.overlay_x, (g.overlay_y - height).max(0.0));
        if !pointer_down {
            send_if_changed(ctx, "ov-pos", want.to_vec2(), ViewportCommand::OuterPosition(want));
        }
    }
    if info.inner_rect.is_some() {
        let size = Vec2::new(width, height);
        send_if_changed(ctx, "ov-size", size, ViewportCommand::InnerSize(size));
    }
}

pub fn place_preset(s: &mut Settings, monitor: Vec2, where_: u8) {
    s.overlay_x = ((monitor.x - s.overlay_width) / 2.0).max(0.0);
    s.overlay_y = match where_ { 1 => 40.0 + s.overlay_font_size * 4.0, 2 => monitor.y / 2.0 + 60.0, _ => monitor.y - 90.0 };
}

// ================================================================== плаваюча панель
pub fn show_panel(ctx: &egui::Context, shared: Arc<Shared>) {
    let builder = ViewportBuilder::default()
        .with_title("STRILA · panel")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_inner_size([420.0, 46.0]);
    ctx.show_viewport_deferred(ViewportId::from_hash_of(PANEL_ID), builder, move |ctx, _class| {
        panel_frame(ctx, &shared);
    });
}

fn fmt_ms(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn fmt_hms(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Текст «до ротації» і чи вже минув м'який ліміт.
pub fn rotation_text(s: &Settings, conn_age: f64) -> (String, bool) {
    let soft = s.rotate_soft_min * 60.0;
    let hard = s.rotate_hard_min * 60.0;
    if s.session_strategy == "overlap" && conn_age < soft {
        (format!("⟳ {}", fmt_ms(soft - conn_age)), false)
    } else {
        (format!("⟳ ≤{}", fmt_ms(hard - conn_age)), true)
    }
}

fn panel_frame(ctx: &egui::Context, shared: &Arc<Shared>) {
    {
        let g = shared.settings.lock().unwrap();
        let (o, p, k) = (g.overlay_enabled, g.floating_enabled, g.spk_floating);
        drop(g);
        guard_stray_windows(ctx, o, p, k);
    }
    let s = shared.settings.lock().unwrap().clone();
    let e = s.effective();
    let (running, starting, metrics) = {
        let l = shared.live.lock().unwrap();
        (l.running, l.starting, l.metrics.clone())
    };
    let paused = shared.ctrl.paused.load(std::sync::atomic::Ordering::Relaxed);
    let cost = shared.dialogue_cost();
    let info = ctx.input(|i| i.viewport().clone());
    let mut measured = Vec2::ZERO;
    let p = Pal::new(true);
    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
        let frame = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(4, 4));
        let r = frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                // ручка перетягування
                let (hr, h) = ui.allocate_exact_size(Vec2::new(16.0, 32.0), Sense::click_and_drag());
                paint_icon(ui.painter(), Rect::from_center_size(hr.center(), Vec2::splat(16.0)), Icon::Grip,
                           if h.hovered() { p.text } else { p.text3 });
                let h = h.on_hover_text(t("panel.handle_hint"));
                if h.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                h.context_menu(|ui| {
                    let mut g = shared.settings.lock().unwrap();
                    ui.checkbox(&mut g.floating_show_rotation, t("panel.rot_menu"));
                    ui.checkbox(&mut g.floating_show_cost, t("panel.cost_menu"));
                    ui.checkbox(&mut g.floating_show_elapsed, t("panel.time_menu"));
                    ui.separator();
                    let mut mic = g.parallel_reverse;
                    drop(g);
                    if ui.checkbox(&mut mic, format!("{} · F7", t("tog.mic"))).clicked() {
                        shared.toggle_mic_reply();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button(t("panel.open_main")).clicked() {
                        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
                        ui.close_menu();
                    }
                });
                if h.double_clicked() {
                    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
                }
                ui.add_space(2.0);
                led(ui, if starting || paused { p.warn } else if running { p.ok } else { p.text3 }, 7.0);
                ui.add_space(4.0);
                // напрямок: одна кнопка у кольорі напрямку
                let rev = s.is_reverse();
                let label = if s.parallel_reverse {
                    format!("{} ⇄ {}", s.source_lang.to_uppercase(), s.target_lang.to_uppercase())
                } else {
                    format!("{} → {}", e.source_lang.to_uppercase(), e.target_lang.to_uppercase())
                };
                let (dr, dresp) = ui.allocate_exact_size(Vec2::new(84.0, 32.0), Sense::click());
                let base = p.dir(rev);
                let fill = if dresp.is_pointer_button_down_on() { base.gamma_multiply(0.8) } else if dresp.hovered() { base.gamma_multiply(1.12) } else { base };
                ui.painter().rect_filled(dr, 0.0, fill);
                ui.painter().text(dr.center(), Align2::CENTER_CENTER, label, semibold(13.0), Color32::WHITE);
                if dresp.on_hover_text(format!("{} · F8", t("aud.reverse"))).clicked() {
                    shared.toggle_direction();
                }
                // «Моя відповідь»: говорити з перекладом у віртуальний мікрофон
                let mic_tip = format!("{} · F7", t("tog.mic"));
                if icon_button(ui, &p, if s.parallel_reverse { Icon::Mic } else { Icon::MicOff }, 32.0, s.parallel_reverse, &mic_tip).clicked() {
                    shared.toggle_mic_reply();
                }
                let item = |ui: &mut egui::Ui, icon: Option<Icon>, txt: String, col: Color32| {
                    ui.add_space(6.0);
                    if let Some(icon) = icon {
                        let (ir, _) = ui.allocate_exact_size(Vec2::new(14.0, 32.0), Sense::hover());
                        paint_icon(ui.painter(), Rect::from_center_size(ir.center(), Vec2::splat(14.0)), icon, p.text3);
                    }
                    ui.label(egui::RichText::new(txt).font(mono(12.5)).color(col));
                };
                if s.floating_show_rotation {
                    let (txt, warn) = match &metrics {
                        Some(m) if running => {
                            let (t_, w) = rotation_text(&s, m.conn_age);
                            (t_.trim_start_matches("⟳ ").to_string(), w)
                        }
                        _ => ("--:--".into(), false),
                    };
                    item(ui, Some(Icon::Rotate), txt, if warn { p.warn } else { p.text });
                }
                if s.floating_show_elapsed {
                    item(ui, Some(Icon::Clock), fmt_hms(metrics.as_ref().filter(|_| running).map(|m| m.elapsed).unwrap_or(0.0)), p.text);
                }
                if s.floating_show_cost {
                    item(ui, None, format!("USD {cost:.3}"), p.text);
                }
                ui.add_space(6.0);
                vsep(ui, &p, 22.0);
                ui.add_space(2.0);
                // старт/стоп
                let (rr, rresp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
                let active = running || starting;
                let rc = if active { p.err } else { p.accent };
                ui.painter().rect_filled(rr, 0.0, if rresp.hovered() { rc.gamma_multiply(1.12) } else { rc });
                paint_icon(ui.painter(), Rect::from_center_size(rr.center(), Vec2::splat(16.0)), if active { Icon::Stop } else { Icon::Play }, Color32::WHITE);
                if rresp.on_hover_text(if active { t("btn.stop") } else { t("btn.start") }).clicked() {
                    shared.toggle_run();
                }
                if icon_button(ui, &p, Icon::Pause, 32.0, paused, t("tog.pause")).clicked() {
                    shared.toggle_pause();
                }
                if icon_button(ui, &p, if s.voice_enabled { Icon::Speaker } else { Icon::Mute }, 32.0, false, t("tog.voice")).clicked() {
                    shared.toggle_voice();
                }
            });
        });
        measured = r.response.rect.size();
    });
    // автопідбір розміру та запам'ятовування позиції
    if info.inner_rect.is_some() && measured.x > 10.0 {
        send_if_changed(ctx, "panel-size", measured, ViewportCommand::InnerSize(measured));
    }
    if let Some(outer) = info.outer_rect {
        let mut g = shared.settings.lock().unwrap();
        let monitor = info.monitor_size.unwrap_or(Vec2::new(1920.0, 1080.0));
        if g.floating_x < 0.0 || g.floating_y < 0.0 {
            g.floating_x = (monitor.x - measured.x - 30.0).max(0.0);
            g.floating_y = 30.0;
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(g.floating_x, g.floating_y)));
        } else if ctx.input(|i| i.pointer.any_released()) {
            g.floating_x = outer.min.x;
            g.floating_y = outer.min.y;
        } else if !ctx.input(|i| i.pointer.primary_down()) && (outer.min - Pos2::new(g.floating_x, g.floating_y)).length() > 2.0
            && ctx.cumulative_pass_nr() < 3 {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(g.floating_x, g.floating_y)));
        }
    }
    if running {
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}
