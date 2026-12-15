//! Системні шрифти (Windows: C:\Windows\Fonts) + запасні шрифти egui.
use egui::{FontData, FontDefinitions, FontFamily};
use std::path::PathBuf;
use std::sync::Arc;

/// (назва, звичайний файл, жирний файл)
const CANDIDATES: &[(&str, &[&str], &[&str])] = &[
    ("Segoe UI", &["segoeui.ttf"], &["segoeuib.ttf"]),
    ("Segoe UI Semibold", &["seguisb.ttf"], &["segoeuib.ttf"]),
    ("Arial", &["arial.ttf", "LiberationSans-Regular.ttf"], &["arialbd.ttf", "LiberationSans-Bold.ttf"]),
    ("Calibri", &["calibri.ttf"], &["calibrib.ttf"]),
    ("Verdana", &["verdana.ttf"], &["verdanab.ttf"]),
    ("Tahoma", &["tahoma.ttf"], &["tahomabd.ttf"]),
    ("Georgia", &["georgia.ttf"], &["georgiab.ttf"]),
    ("Times New Roman", &["times.ttf"], &["timesbd.ttf"]),
    ("Consolas", &["consola.ttf"], &["consolab.ttf"]),
    ("DejaVu Sans", &["DejaVuSans.ttf"], &["DejaVuSans-Bold.ttf"]),
    ("Noto Sans", &["NotoSans-Regular.ttf"], &["NotoSans-Bold.ttf"]),
];

const SYMBOL_FILES: &[&str] = &["seguisym.ttf", "DejaVuSans.ttf"];
const LAST_RESORT: &[&str] = &["seguiemj.ttf"];

fn font_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        v.push(PathBuf::from(win).join("Fonts"));
        if let Some(local) = dirs::data_local_dir() {
            v.push(local.join("Microsoft").join("Windows").join("Fonts"));
        }
    } else {
        for d in ["/usr/share/fonts/truetype/dejavu", "/usr/share/fonts/truetype/dejavu/", "/usr/share/fonts/truetype/liberation", "/usr/share/fonts/truetype/noto",
                  "/usr/share/fonts/truetype/msttcorefonts", "/usr/share/fonts/TTF"] {
            v.push(PathBuf::from(d));
        }
    }
    v
}

fn read_font(files: &[&str]) -> Option<Vec<u8>> {
    for d in font_dirs() {
        for f in files {
            let p = d.join(f);
            if let Ok(b) = std::fs::read(&p) {
                return Some(b);
            }
        }
    }
    None
}

pub struct LoadedFonts {
    pub names: Vec<String>,
}

pub fn bold_family(name: &str) -> String {
    format!("{name} Bold")
}

/// Встановлює шрифти й повертає список доступних назв для субтитрів.
pub fn install(ctx: &egui::Context) -> LoadedFonts {
    let mut defs = FontDefinitions::default();
    let default_prop = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut symbols = Vec::new();
    for f in SYMBOL_FILES {
        if let Some(b) = read_font(&[f]) {
            let key = format!("sym:{f}");
            defs.font_data.insert(key.clone(), Arc::new(FontData::from_owned(b)));
            symbols.push(key);
        }
    }
    // кольорові емодзі Windows — в самому кінці (після шрифтів egui з монохромними іконками)
    let mut last = Vec::new();
    for f in LAST_RESORT {
        if let Some(b) = read_font(&[f]) {
            let key = format!("last:{f}");
            defs.font_data.insert(key.clone(), Arc::new(FontData::from_owned(b)));
            last.push(key);
        }
    }
    let default_prop: Vec<String> = default_prop.into_iter().chain(last.into_iter()).collect();
    let mut names = Vec::new();
    for (name, reg, bold) in CANDIDATES {
        let Some(r) = read_font(reg) else { continue };
        let rk = format!("{name}:regular");
        defs.font_data.insert(rk.clone(), Arc::new(FontData::from_owned(r)));
        let mut fam = vec![rk.clone()];
        fam.extend(symbols.iter().cloned());
        fam.extend(default_prop.iter().cloned());
        defs.families.insert(FontFamily::Name((*name).into()), fam.clone());
        let bk = if let Some(b) = read_font(bold) {
            let k = format!("{name}:bold");
            defs.font_data.insert(k.clone(), Arc::new(FontData::from_owned(b)));
            k
        } else {
            rk.clone()
        };
        let mut bfam = vec![bk];
        bfam.extend(symbols.iter().cloned());
        bfam.extend(default_prop.iter().cloned());
        defs.families.insert(FontFamily::Name(bold_family(name).into()), bfam);
        names.push(name.to_string());
    }
    // інтерфейс: Segoe UI (Windows) або DejaVu/Noto, далі символи й шрифти egui
    let ui_font = ["Segoe UI", "Noto Sans", "DejaVu Sans", "Arial"].iter().find(|n| names.iter().any(|x| x == *n));
    if let Some(n) = ui_font {
        let mut prop = vec![format!("{n}:regular")];
        prop.extend(symbols.iter().cloned());
        prop.extend(default_prop.iter().cloned());
        defs.families.insert(FontFamily::Proportional, prop);
    } else if !symbols.is_empty() {
        let mut prop = default_prop.clone();
        prop.extend(symbols.iter().cloned());
        defs.families.insert(FontFamily::Proportional, prop);
    }
    // власна «жирна» родина для інтерфейсу
    let ui_bold = ui_font.map(|n| bold_family(n));
    if let Some(b) = ui_bold.and_then(|b| defs.families.get(&FontFamily::Name(b.into())).cloned()) {
        defs.families.insert(FontFamily::Name("ui-bold".into()), b);
    } else {
        let p = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        defs.families.insert(FontFamily::Name("ui-bold".into()), p);
    }
    // напівжирний для заголовків: Segoe UI Semibold, інакше жирний
    let semi = ["Segoe UI Semibold", "Segoe UI", "Noto Sans", "DejaVu Sans", "Arial"].iter()
        .find_map(|n| {
            let fam = if *n == "Segoe UI Semibold" { n.to_string() } else { bold_family(n) };
            defs.families.get(&FontFamily::Name(fam.into())).cloned()
        });
    let semi = semi.unwrap_or_else(|| defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    defs.families.insert(FontFamily::Name("ui-semibold".into()), semi);
    // моноширинний: Consolas, далі стандартний
    if let Some(c) = read_font(&["consola.ttf", "DejaVuSansMono.ttf"]) {
        defs.font_data.insert("mono:main".into(), Arc::new(FontData::from_owned(c)));
        let mut m = vec!["mono:main".to_string()];
        m.extend(defs.families.get(&FontFamily::Monospace).cloned().unwrap_or_default());
        defs.families.insert(FontFamily::Monospace, m);
    }
    // піксельний шрифт для схеми етапів (Press Start 2P, SIL OFL 1.1, кирилиця включно)
    defs.font_data.insert("pixel:main".into(), Arc::new(FontData::from_static(include_bytes!("../../assets/fonts/PressStart2P-Regular.ttf"))));
    let mut px = vec!["pixel:main".to_string()];
    px.extend(defs.families.get(&FontFamily::Monospace).cloned().unwrap_or_default());
    defs.families.insert(FontFamily::Name("pixel".into()), px);
    if names.is_empty() {
        names.push("Default".into());
        defs.families.insert(FontFamily::Name("Default".into()), default_prop.clone());
        defs.families.insert(FontFamily::Name(bold_family("Default").into()), default_prop);
    }
    ctx.set_fonts(defs);
    LoadedFonts { names }
}

pub fn family_for(names: &[String], name: &str, bold: bool) -> FontFamily {
    let n = if names.iter().any(|x| x == name) { name.to_string() } else { names.first().cloned().unwrap_or_default() };
    if n.is_empty() {
        return FontFamily::Proportional;
    }
    FontFamily::Name(if bold { bold_family(&n) } else { n }.into())
}
