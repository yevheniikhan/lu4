//! Дизайн-система STRILA: палітра, векторні іконки, квадратні елементи керування в стилі професійних
//! застосунків (тонкі розділювачі, один акцентний колір, без заокруглень і емодзі).
use egui::{Align2, Color32, FontFamily, FontId, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, Ui, Vec2};

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    pub app: Color32,      // фон вікна
    pub panel: Color32,    // панелі (тулбар, інспектор)
    pub surface: Color32,  // робоча поверхня (транскрипт)
    pub raised: Color32,   // кнопки, поля
    pub hover: Color32,
    pub pressed: Color32,
    pub border: Color32,
    pub divider: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    pub accent_dim: Color32,
    pub reverse: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub err: Color32,
    pub meter_off: Color32,
}

impl Pal {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                app: Color32::from_rgb(0x1E, 0x1E, 0x1E),
                panel: Color32::from_rgb(0x25, 0x25, 0x25),
                surface: Color32::from_rgb(0x19, 0x19, 0x19),
                raised: Color32::from_rgb(0x32, 0x32, 0x32),
                hover: Color32::from_rgb(0x3D, 0x3D, 0x3D),
                pressed: Color32::from_rgb(0x48, 0x48, 0x48),
                border: Color32::from_rgb(0x44, 0x44, 0x44),
                divider: Color32::from_rgb(0x33, 0x33, 0x33),
                text: Color32::from_rgb(0xE8, 0xE8, 0xE8),
                text2: Color32::from_rgb(0xA6, 0xA6, 0xA6),
                text3: Color32::from_rgb(0x74, 0x74, 0x74),
                accent: Color32::from_rgb(0x37, 0x8E, 0xF0),
                accent_dim: Color32::from_rgb(0x1F, 0x3F, 0x66),
                reverse: Color32::from_rgb(0xE6, 0x86, 0x19),
                ok: Color32::from_rgb(0x2D, 0x9D, 0x78),
                warn: Color32::from_rgb(0xE9, 0xA2, 0x3B),
                err: Color32::from_rgb(0xE3, 0x48, 0x50),
                meter_off: Color32::from_rgb(0x2C, 0x2C, 0x2C),
            }
        } else {
            Self {
                dark,
                app: Color32::from_rgb(0xF3, 0xF3, 0xF3),
                panel: Color32::from_rgb(0xFA, 0xFA, 0xFA),
                surface: Color32::WHITE,
                raised: Color32::from_rgb(0xEC, 0xEC, 0xEC),
                hover: Color32::from_rgb(0xE1, 0xE1, 0xE1),
                pressed: Color32::from_rgb(0xD4, 0xD4, 0xD4),
                border: Color32::from_rgb(0xC8, 0xC8, 0xC8),
                divider: Color32::from_rgb(0xDE, 0xDE, 0xDE),
                text: Color32::from_rgb(0x1D, 0x1D, 0x1F),
                text2: Color32::from_rgb(0x5C, 0x5C, 0x60),
                text3: Color32::from_rgb(0x8E, 0x8E, 0x93),
                accent: Color32::from_rgb(0x0D, 0x66, 0xD0),
                accent_dim: Color32::from_rgb(0xD6, 0xE6, 0xFA),
                reverse: Color32::from_rgb(0xC7, 0x6A, 0x0A),
                ok: Color32::from_rgb(0x12, 0x80, 0x5C),
                warn: Color32::from_rgb(0xB5, 0x6E, 0x00),
                err: Color32::from_rgb(0xC9, 0x25, 0x2D),
                meter_off: Color32::from_rgb(0xDD, 0xDD, 0xDD),
            }
        }
    }

    pub fn dir(&self, reverse: bool) -> Color32 {
        if reverse { self.reverse } else { self.accent }
    }
}

pub fn ui_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ui-semibold".into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// Піксельний шрифт (Press Start 2P): найчіткіший при 8 px і кратних розмірах.
pub fn pixel(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("pixel".into()))
}

/// Малий підпис великими літерами з розрядкою (як у панелях Adobe).
pub fn caps(text: &str, p: &Pal) -> RichText {
    RichText::new(text.to_uppercase()).font(semibold(10.5)).color(p.text3).extra_letter_spacing(0.8)
}

// ================================================================== іконки
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(dead_code)]
pub enum Icon {
    Play, Stop, Pause, Swap, Speaker, Mute, Subtitles, Panel, Key, Mic, Clock, Document, List, Folder,
    Export, Plus, Close, External, Contrast, Grip, Rotate, Refresh, Plug, Tone, ChevronDown, ChevronRight, MicOff, Duplex,
    Keyboard, Headphones,
}

fn arc(c: Pos2, r: f32, a0: f32, a1: f32, n: usize) -> Vec<Pos2> {
    (0..=n).map(|i| {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        Pos2::new(c.x + r * a.cos(), c.y + r * a.sin())
    }).collect()
}

/// Малює лінійну іконку в квадраті rect (сітка 16×16).
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, col: Color32) {
    let s = rect.width().min(rect.height()) / 16.0;
    let o = rect.center() - Vec2::splat(8.0 * s);
    let p = |x: f32, y: f32| Pos2::new(o.x + x * s, o.y + y * s);
    let st = Stroke::new(1.4 * s.max(0.8), col);
    let line = |a: Pos2, b: Pos2| painter.line_segment([a, b], st);
    let poly = |pts: Vec<Pos2>| painter.add(Shape::line(pts, st));
    let fill = |pts: Vec<Pos2>| painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
    match icon {
        Icon::Play => { fill(vec![p(4.0, 2.5), p(13.0, 8.0), p(4.0, 13.5)]); }
        Icon::Stop => { painter.rect_filled(Rect::from_min_max(p(3.5, 3.5), p(12.5, 12.5)), 0.0, col); }
        Icon::Pause => {
            painter.rect_filled(Rect::from_min_max(p(4.0, 3.0), p(6.8, 13.0)), 0.0, col);
            painter.rect_filled(Rect::from_min_max(p(9.2, 3.0), p(12.0, 13.0)), 0.0, col);
        }
        Icon::Swap => {
            line(p(2.0, 5.5), p(13.5, 5.5)); poly(vec![p(10.5, 2.5), p(13.5, 5.5), p(10.5, 8.5)]);
            line(p(14.0, 10.5), p(2.5, 10.5)); poly(vec![p(5.5, 7.5), p(2.5, 10.5), p(5.5, 13.5)]);
        }
        Icon::Speaker | Icon::Mute => {
            poly(vec![p(2.0, 6.0), p(5.0, 6.0), p(8.5, 3.0), p(8.5, 13.0), p(5.0, 10.0), p(2.0, 10.0), p(2.0, 6.0)]);
            if icon == Icon::Speaker {
                poly(arc(p(8.5, 8.0), 3.2 * s, -0.9, 0.9, 8));
                poly(arc(p(8.5, 8.0), 5.8 * s, -0.9, 0.9, 10));
            } else {
                line(p(10.5, 5.5), p(14.5, 10.5));
                line(p(14.5, 5.5), p(10.5, 10.5));
            }
        }
        Icon::Subtitles => {
            painter.rect_stroke(Rect::from_min_max(p(1.5, 3.0), p(14.5, 13.0)), 0.0, st, egui::StrokeKind::Inside);
            line(p(4.0, 8.5), p(12.0, 8.5));
            line(p(5.5, 10.8), p(10.5, 10.8));
        }
        Icon::Panel => {
            painter.rect_stroke(Rect::from_min_max(p(1.5, 4.0), p(14.5, 12.0)), 0.0, st, egui::StrokeKind::Inside);
            painter.rect_filled(Rect::from_min_max(p(1.5, 4.0), p(14.5, 6.6)), 0.0, col);
        }
        Icon::Key => {
            poly(arc(p(5.0, 8.0), 3.0 * s, 0.0, std::f32::consts::TAU, 20));
            line(p(8.0, 8.0), p(14.5, 8.0));
            line(p(12.5, 8.0), p(12.5, 10.5));
            line(p(10.5, 8.0), p(10.5, 10.0));
        }
        Icon::Mic | Icon::MicOff => {
            painter.rect_stroke(Rect::from_min_max(p(6.0, 1.5), p(10.0, 9.5)), 0.0, st, egui::StrokeKind::Inside);
            poly(vec![p(3.5, 7.5), p(3.5, 9.0), p(5.0, 11.5), p(11.0, 11.5), p(12.5, 9.0), p(12.5, 7.5)]);
            line(p(8.0, 11.5), p(8.0, 14.5));
            line(p(5.5, 14.5), p(10.5, 14.5));
            if icon == Icon::MicOff {
                // перекреслення
                line(p(2.0, 2.0), p(14.0, 14.0));
            }
        }
        Icon::Clock => {
            poly(arc(p(8.0, 8.0), 6.3 * s, 0.0, std::f32::consts::TAU, 28));
            line(p(8.0, 8.0), p(8.0, 4.0));
            line(p(8.0, 8.0), p(11.0, 9.5));
        }
        Icon::Document => {
            poly(vec![p(3.5, 1.5), p(9.5, 1.5), p(12.5, 4.5), p(12.5, 14.5), p(3.5, 14.5), p(3.5, 1.5)]);
            line(p(6.0, 7.0), p(10.0, 7.0));
            line(p(6.0, 9.5), p(10.0, 9.5));
            line(p(6.0, 12.0), p(9.0, 12.0));
        }
        Icon::List => {
            for y in [4.0, 8.0, 12.0] {
                painter.rect_filled(Rect::from_min_max(p(2.0, y - 0.9), p(3.8, y + 0.9)), 0.0, col);
                line(p(6.0, y), p(14.0, y));
            }
        }
        Icon::Folder => {
            poly(vec![p(1.5, 3.5), p(6.0, 3.5), p(7.5, 5.0), p(14.5, 5.0), p(14.5, 13.0), p(1.5, 13.0), p(1.5, 3.5)]);
        }
        Icon::Export => {
            line(p(8.0, 1.5), p(8.0, 10.0));
            poly(vec![p(5.0, 7.0), p(8.0, 10.0), p(11.0, 7.0)]);
            poly(vec![p(2.0, 10.0), p(2.0, 14.0), p(14.0, 14.0), p(14.0, 10.0)]);
        }
        Icon::Plus => { line(p(8.0, 2.5), p(8.0, 13.5)); line(p(2.5, 8.0), p(13.5, 8.0)); }
        Icon::Close => { line(p(3.5, 3.5), p(12.5, 12.5)); line(p(12.5, 3.5), p(3.5, 12.5)); }
        Icon::External => {
            poly(vec![p(9.0, 2.5), p(2.5, 2.5), p(2.5, 13.5), p(13.5, 13.5), p(13.5, 7.0)]);
            line(p(7.5, 8.5), p(14.0, 2.0));
            poly(vec![p(10.0, 2.0), p(14.0, 2.0), p(14.0, 6.0)]);
        }
        Icon::Contrast => {
            poly(arc(p(8.0, 8.0), 6.0 * s, 0.0, std::f32::consts::TAU, 28));
            let mut half = arc(p(8.0, 8.0), 6.0 * s, -std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2, 16);
            half.push(p(8.0, 8.0));
            fill(half);
        }
        Icon::Grip => {
            for (x, y) in [(6.0, 4.0), (10.0, 4.0), (6.0, 8.0), (10.0, 8.0), (6.0, 12.0), (10.0, 12.0)] {
                painter.rect_filled(Rect::from_center_size(p(x, y), Vec2::splat(1.8 * s)), 0.0, col);
            }
        }
        Icon::Rotate | Icon::Refresh => {
            poly(arc(p(8.0, 8.0), 5.5 * s, -2.4, 2.6, 24));
            let tip = arc(p(8.0, 8.0), 5.5 * s, 2.6, 2.6, 1)[0];
            poly(vec![Pos2::new(tip.x - 3.0 * s, tip.y - 0.5 * s), tip, Pos2::new(tip.x + 0.4 * s, tip.y - 3.2 * s)]);
        }
        Icon::Plug => {
            line(p(6.0, 1.5), p(6.0, 5.0)); line(p(10.0, 1.5), p(10.0, 5.0));
            poly(vec![p(3.5, 5.0), p(12.5, 5.0), p(12.5, 8.5), p(9.5, 11.5), p(6.5, 11.5), p(3.5, 8.5), p(3.5, 5.0)]);
            line(p(8.0, 11.5), p(8.0, 14.5));
        }
        Icon::Tone => {
            let pts: Vec<Pos2> = (0..=32).map(|i| {
                let x = 1.5 + 13.0 * i as f32 / 32.0;
                p(x, 8.0 - 4.5 * ((x - 1.5) / 13.0 * std::f32::consts::TAU * 2.0).sin())
            }).collect();
            poly(pts);
        }
        Icon::Duplex => {
            // дві репліки назустріч одна одній
            poly(vec![p(1.5, 3.0), p(9.5, 3.0), p(9.5, 8.0), p(5.0, 8.0), p(2.5, 10.5), p(2.5, 8.0), p(1.5, 8.0), p(1.5, 3.0)]);
            poly(vec![p(11.5, 6.0), p(14.5, 6.0), p(14.5, 11.0), p(13.5, 11.0), p(13.5, 13.5), p(11.0, 11.0), p(6.5, 11.0), p(6.5, 10.0)]);
        }
        Icon::Keyboard => {
            // клавіатура: рамка, два ряди клавіш і пробіл
            painter.rect_stroke(Rect::from_min_max(p(1.0, 4.0), p(15.0, 12.5)), 1.5 * s, st, egui::StrokeKind::Inside);
            for (y, xs) in [(6.6, [3.5, 6.0, 8.5, 11.0, 13.0]), (8.6, [4.5, 7.0, 9.5, 12.0, 12.0])] {
                for x in xs { painter.rect_filled(Rect::from_center_size(p(x, y), Vec2::splat(1.3 * s)), 0.0, col); }
            }
            line(p(5.0, 10.6), p(11.0, 10.6));
        }
        Icon::Headphones => {
            // дуга оголів'я й дві чашки
            poly(arc(p(8.0, 9.0), 5.5 * s, std::f32::consts::PI, 2.0 * std::f32::consts::PI, 14));
            painter.rect_filled(Rect::from_min_max(p(1.8, 8.6), p(4.6, 13.6)), 1.0 * s, col);
            painter.rect_filled(Rect::from_min_max(p(11.4, 8.6), p(14.2, 13.6)), 1.0 * s, col);
        }
        Icon::ChevronDown => { poly(vec![p(4.0, 6.0), p(8.0, 10.0), p(12.0, 6.0)]); }
        Icon::ChevronRight => { poly(vec![p(6.0, 4.0), p(10.0, 8.0), p(6.0, 12.0)]); }
    }
}

// ================================================================== елементи керування
/// Квадратна кнопка-іконка (тулбари, рейка інспектора).
pub fn icon_button(ui: &mut Ui, p: &Pal, icon: Icon, size: f32, active: bool, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let painter = ui.painter();
    let bg = if resp.is_pointer_button_down_on() { p.pressed } else if resp.hovered() { p.hover } else { Color32::TRANSPARENT };
    painter.rect_filled(rect, 0.0, bg);
    let col = if active { p.text } else if resp.hovered() { p.text } else { p.text2 };
    paint_icon(painter, rect.shrink(size * 0.25), icon, col);
    resp.on_hover_text(tip)
}

/// Кнопка з іконкою і підписом. variant: 0 звичайна, 1 акцентна, 2 небезпечна (червона).
pub fn button(ui: &mut Ui, p: &Pal, icon: Option<Icon>, label: &str, variant: u8, min_w: f32, h: f32) -> Response {
    let font = if variant == 0 { ui_font(13.0) } else { semibold(13.0) };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, Color32::WHITE);
    let icon_w = if icon.is_some() { 22.0 } else { 0.0 };
    let w = (galley.size().x + icon_w + 24.0).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let (base, fg) = match variant {
        1 => (p.accent, Color32::WHITE),
        2 => (p.err, Color32::WHITE),
        3 => (p.reverse, Color32::WHITE),
        _ => (p.raised, p.text),
    };
    let bg = if resp.is_pointer_button_down_on() {
        if variant == 0 { p.pressed } else { base.gamma_multiply(0.8) }
    } else if resp.hovered() {
        if variant == 0 { p.hover } else { base.gamma_multiply(1.15) }
    } else { base };
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, bg);
    if variant == 0 {
        painter.rect_stroke(rect, 0.0, Stroke::new(1.0_f32, p.border), egui::StrokeKind::Inside);
    }
    let total = galley.size().x + icon_w;
    let x0 = rect.center().x - total / 2.0;
    if let Some(ic) = icon {
        paint_icon(painter, Rect::from_center_size(Pos2::new(x0 + 8.0, rect.center().y), Vec2::splat(14.0)), ic, fg);
    }
    painter.galley_with_override_text_color(Pos2::new(x0 + icon_w, rect.center().y - galley.size().y / 2.0), galley, fg);
    resp
}

/// Перемикач у тулбарі: іконка + підпис, увімкнений стан = світліший фон і акцентна лінія знизу.
pub fn toggle(ui: &mut Ui, p: &Pal, icon: Icon, label: &str, on: bool, tip: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), ui_font(12.5), Color32::WHITE);
    let w = galley.size().x + 36.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::click());
    let painter = ui.painter();
    let bg = if resp.is_pointer_button_down_on() { p.pressed } else if resp.hovered() { p.hover } else if on { p.raised } else { Color32::TRANSPARENT };
    painter.rect_filled(rect, 0.0, bg);
    let fg = if on { p.text } else { p.text2 };
    paint_icon(painter, Rect::from_center_size(Pos2::new(rect.left() + 15.0, rect.center().y), Vec2::splat(15.0)), icon, fg);
    painter.galley_with_override_text_color(Pos2::new(rect.left() + 28.0, rect.center().y - galley.size().y / 2.0), galley, fg);
    if on {
        painter.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 2.0), rect.right_bottom()), 0.0, p.accent);
    }
    resp.on_hover_text(tip)
}

/// Сегментований вибір (квадратний), повертає true при зміні.
pub fn segmented(ui: &mut Ui, p: &Pal, value: &mut String, options: &[(&str, String)], colours: Option<&[Color32]>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let n = options.len();
        for (i, (code, label)) in options.iter().enumerate() {
            let sel = value == code;
            let galley = ui.painter().layout_no_wrap(label.clone(), if sel { semibold(12.5) } else { ui_font(12.5) }, Color32::WHITE);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 24.0, 28.0), Sense::click());
            let on_col = colours.and_then(|c| c.get(i).copied()).unwrap_or(p.accent);
            let bg = if sel { on_col } else if resp.hovered() { p.hover } else { p.raised };
            let painter = ui.painter();
            painter.rect_filled(rect, 0.0, bg);
            painter.rect_stroke(rect, 0.0, Stroke::new(1.0_f32, if sel { on_col } else { p.border }), egui::StrokeKind::Inside);
            if i + 1 < n && !sel {
                painter.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0_f32, p.border));
            }
            painter.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley,
                                                    if sel { Color32::WHITE } else { p.text2 });
            if resp.clicked() && !sel {
                *value = code.to_string();
                changed = true;
            }
        }
    });
    changed
}

/// Тонкий вертикальний розділювач у рядку.
pub fn vsep(ui: &mut Ui, p: &Pal, h: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(13.0, h), Sense::hover());
    ui.painter().line_segment([Pos2::new(rect.center().x, rect.top()), Pos2::new(rect.center().x, rect.bottom())],
                              Stroke::new(1.0_f32, p.divider));
}

/// Горизонтальна лінія на всю ширину.
pub fn hrule(ui: &mut Ui, p: &Pal) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.divider);
}

/// Сегментний індикатор рівня (−60…0 дБ), як у звукових програмах.
#[allow(dead_code)]
pub fn meter(ui: &mut Ui, p: &Pal, db: f32, w: f32, h: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    paint_meter(ui.painter(), p, rect, db);
}

/// Два індикатори (вхід / вихід) з підписами в одному блоці тулбара.
pub fn meter_pair(ui: &mut Ui, p: &Pal, labels: [&str; 2], dbs: [f32; 2], w: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
    let painter = ui.painter();
    let lw = 44.0;
    for k in 0..2 {
        let y = rect.top() + 4.0 + k as f32 * 14.0;
        painter.text(Pos2::new(rect.left(), y + 3.5), Align2::LEFT_CENTER, labels[k].to_uppercase(), semibold(9.0), p.text3);
        paint_meter(painter, p, Rect::from_min_size(Pos2::new(rect.left() + lw, y), Vec2::new(w - lw, 7.0)), dbs[k]);
    }
    resp
}

pub fn paint_meter(painter: &egui::Painter, p: &Pal, rect: Rect, db: f32) {
    let (w, h) = (rect.width(), rect.height());
    let segs = 24usize;
    let gap = 1.0;
    let sw = (w - gap * (segs as f32 - 1.0)) / segs as f32;
    let lit = (((db + 60.0) / 60.0).clamp(0.0, 1.0) * segs as f32).round() as usize;
    for i in 0..segs {
        let x = rect.left() + i as f32 * (sw + gap);
        let r = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(sw, h));
        let level = -60.0 + 60.0 * (i as f32 + 1.0) / segs as f32;
        let on = if level > -3.0 { p.err } else if level > -12.0 { p.warn } else { p.ok };
        painter.rect_filled(r, 0.0, if i < lit { on } else { p.meter_off });
    }
}

/// Квадратний індикатор стану (LED).
pub fn led(ui: &mut Ui, col: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size + 6.0), Sense::hover());
    ui.painter().rect_filled(Rect::from_center_size(rect.center(), Vec2::splat(size)), 0.0, col);
}

/// Значення з підписом (таймкод, лічильники) для тулбара.
pub fn readout(ui: &mut Ui, p: &Pal, label: &str, value: &str, value_col: Color32, min_w: f32) -> Response {
    let lw = ui.painter().layout_no_wrap(label.to_uppercase(), semibold(9.5), p.text3).size().x;
    let vw = ui.painter().layout_no_wrap(value.to_string(), mono(15.0), value_col).size().x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(min_w.max(lw).max(vw), 36.0), Sense::hover());
    let painter = ui.painter();
    painter.text(Pos2::new(rect.left(), rect.top() + 1.0), Align2::LEFT_TOP, label.to_uppercase(), semibold(9.5), p.text3);
    painter.text(Pos2::new(rect.left(), rect.bottom() + 1.0), Align2::LEFT_BOTTOM, value, mono(15.0), value_col);
    resp
}

/// Заголовок секції інспектора: верхня лінія + назва великими літерами; повертає стан розгортання.
pub fn section_header(ui: &mut Ui, p: &Pal, id: &str, title: &str, default_open: bool) -> bool {
    let key = egui::Id::new(("sec", id));
    let mut open = ui.data_mut(|d| *d.get_persisted_mut_or(key, default_open));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(rect, 0.0, p.hover.gamma_multiply(0.5));
    }
    painter.line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0_f32, p.divider));
    paint_icon(painter, Rect::from_center_size(Pos2::new(rect.left() + 9.0, rect.center().y), Vec2::splat(11.0)),
               if open { Icon::ChevronDown } else { Icon::ChevronRight }, p.text2);
    painter.text(Pos2::new(rect.left() + 22.0, rect.center().y), Align2::LEFT_CENTER, title.to_uppercase(), semibold(11.0), p.text);
    if resp.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_persisted(key, open));
    }
    open
}

/// Рядок форми: підпис ліворуч фіксованої ширини, елемент праворуч.
pub fn row<R>(ui: &mut Ui, p: &Pal, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let g = ui.painter().layout(label.to_string(), ui_font(12.5), p.text2, 140.0);
        let h = g.size().y.max(26.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(146.0, h), Sense::hover());
        ui.painter().galley(Pos2::new(rect.left(), rect.center().y - g.size().y / 2.0), g, p.text2);
        add(ui)
    }).inner
}

pub fn hint(ui: &mut Ui, p: &Pal, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(ui_font(11.5)).color(p.text3)).wrap());
}

/// Логотип STRILA «еквалайзер»: п'ять вертикальних смуг різної висоти в силуеті кола.
/// Кожна смуга: (лівий край, правий край, відступ зверху й знизу) у системі координат 0–100, коло r = 46.
pub const LOGO_BARS: [(f32, f32, f32); 5] = [(4.0, 20.0, 20.0), (24.0, 40.0, 8.0), (44.0, 56.0, 0.0), (60.0, 76.0, 12.0), (80.0, 96.0, 26.0)];
pub const LOGO_R: f32 = 46.0;

/// Чи належить точка (у координатах 0–100) логотипу.
pub fn logo_contains(x: f32, y: f32) -> bool {
    let (dx, dy) = (x - 50.0, y - 50.0);
    dx * dx + dy * dy <= LOGO_R * LOGO_R
        && LOGO_BARS.iter().any(|&(a, b, t)| x >= a && x <= b && y >= 4.0 + t && y <= 96.0 - t)
}

pub fn paint_logo(painter: &egui::Painter, rect: Rect, fill: Color32) {
    let side = rect.width().min(rect.height());
    let k = side / 100.0;
    let o = Pos2::new(rect.center().x - side / 2.0, rect.center().y - side / 2.0);
    for &(a, b, t) in &LOGO_BARS {
        // перетин прямокутника смуги з колом (опукла фігура)
        let steps = 8;
        let mut top = Vec::new();
        let mut bottom = Vec::new();
        for i in 0..=steps {
            let x = a + (b - a) * i as f32 / steps as f32;
            let h = (LOGO_R * LOGO_R - (x - 50.0) * (x - 50.0)).max(0.0).sqrt();
            let y0 = (50.0 - h).max(4.0 + t);
            let y1 = (50.0 + h).min(96.0 - t);
            if y1 > y0 {
                top.push(o + Vec2::new(x * k, y0 * k));
                bottom.push(o + Vec2::new(x * k, y1 * k));
            }
        }
        bottom.reverse();
        top.extend(bottom);
        if top.len() >= 3 {
            painter.add(Shape::convex_polygon(top, fill, Stroke::NONE));
        }
    }
}
