//! Збереження текстів: Markdown → звичайний текст, HTML і PDF.
//! PDF робиться або через LaTeX (xelatex/lualatex, якщо встановлено MiKTeX чи TeX Live),
//! або друком HTML у вбудованому Microsoft Edge / Chrome без вікна (є на кожному Windows 10/11).

use crate::tools;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn md_parser(md: &str) -> Parser<'_> {
    Parser::new_ext(md, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH)
}

/// Markdown → охайний звичайний текст (заголовки великими літерами не робимо, лише відступи й маркери).
pub fn to_plain(md: &str) -> String {
    let mut out = String::new();
    let mut list_depth: Vec<Option<u64>> = vec![];
    for ev in md_parser(md) {
        match ev {
            Event::Start(Tag::Heading { .. }) => {
                if !out.is_empty() && !out.ends_with("\n\n") {
                    out.push('\n');
                }
            }
            Event::End(TagEnd::Heading(_)) => out.push_str("\n\n"),
            Event::End(TagEnd::Paragraph) => out.push_str(if list_depth.is_empty() { "\n\n" } else { "\n" }),
            Event::Start(Tag::List(start)) => {
                if !list_depth.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                list_depth.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                list_depth.pop();
                if list_depth.is_empty() {
                    out.push('\n');
                }
            }
            Event::Start(Tag::Item) => {
                let indent = "  ".repeat(list_depth.len().saturating_sub(1));
                match list_depth.last_mut() {
                    Some(Some(n)) => {
                        out.push_str(&format!("{indent}{n}. "));
                        *n += 1;
                    }
                    _ => out.push_str(&format!("{indent}• ")),
                }
            }
            Event::End(TagEnd::Item) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push('\n'),
            Event::Rule => out.push_str("\n----\n\n"),
            Event::End(TagEnd::TableCell) => out.push_str(" | "),
            Event::End(TagEnd::TableRow) | Event::End(TagEnd::TableHead) => out.push('\n'),
            _ => {}
        }
    }
    let mut s = out.trim().to_string();
    while s.contains("\n\n\n") {
        s = s.replace("\n\n\n", "\n\n");
    }
    s + "\n"
}

const CSS: &str = r#"
@page { size: A4; margin: 20mm 18mm 20mm 18mm; }
body { font-family: "Segoe UI", "Noto Sans", "DejaVu Sans", Arial, sans-serif; font-size: 11pt; line-height: 1.45; color: #111; }
h1 { font-size: 18pt; margin: 0 0 4mm; } h2 { font-size: 13.5pt; margin: 6mm 0 2mm; } h3 { font-size: 11.5pt; margin: 4mm 0 1.5mm; }
p { margin: 0 0 2.5mm; } ul, ol { margin: 0 0 2.5mm 5mm; padding-left: 4mm; } li { margin: 0 0 1mm; }
table { border-collapse: collapse; width: 100%; margin: 2mm 0 4mm; font-size: 10pt; }
th, td { border: 0.4pt solid #999; padding: 1.2mm 2mm; text-align: left; vertical-align: top; }
th { background: #eee; } code { font-family: Consolas, "DejaVu Sans Mono", monospace; font-size: 9.5pt; }
.meta { color: #555; font-size: 9.5pt; margin-bottom: 5mm; } a { color: #0b57d0; text-decoration: none; }
"#;

/// Markdown → самодостатній HTML для друку.
pub fn to_html(md: &str, title: &str, lang: &str) -> String {
    let mut body = String::new();
    pulldown_cmark::html::push_html(&mut body, md_parser(md));
    format!("<!DOCTYPE html>\n<html lang=\"{lang}\"><head><meta charset=\"utf-8\"><title>{}</title><style>{CSS}</style></head><body>\n{body}</body></html>\n",
            html_escape::encode_text(title))
}

/// Екранування спецсимволів LaTeX.
pub fn tex_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\textbackslash{}"),
            '{' | '}' | '$' | '&' | '#' | '_' | '%' => { o.push('\\'); o.push(c); }
            '~' => o.push_str("\\textasciitilde{}"),
            '^' => o.push_str("\\textasciicircum{}"),
            '<' => o.push_str("\\textless{}"),
            '>' => o.push_str("\\textgreater{}"),
            _ => o.push(c),
        }
    }
    o
}

/// Markdown → документ LaTeX (XeLaTeX/LuaLaTeX, fontspec + polyglossia).
pub fn to_latex(md: &str, title: &str, lang: &str) -> String {
    let mut b = String::new();
    let mut in_table = false;
    let mut row: Vec<String> = vec![];
    let mut cell = String::new();
    let mut cols = 0usize;
    let mut buf_target_cell = false;
    for ev in md_parser(md) {
        let out: &mut String = if buf_target_cell { &mut cell } else { &mut b };
        match ev {
            Event::Start(Tag::Heading { level, .. }) => out.push_str(match level {
                HeadingLevel::H1 => "\\section*{",
                HeadingLevel::H2 => "\\subsection*{",
                _ => "\\subsubsection*{",
            }),
            Event::End(TagEnd::Heading(_)) => out.push_str("}\n"),
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => out.push_str("\n\n"),
            Event::Start(Tag::List(Some(_))) => out.push_str("\\begin{enumerate}\n"),
            Event::Start(Tag::List(None)) => out.push_str("\\begin{itemize}\n"),
            Event::End(TagEnd::List(true)) => out.push_str("\\end{enumerate}\n"),
            Event::End(TagEnd::List(false)) => out.push_str("\\end{itemize}\n"),
            Event::Start(Tag::Item) => out.push_str("\\item "),
            Event::End(TagEnd::Item) => out.push('\n'),
            Event::Start(Tag::Strong) => out.push_str("\\textbf{"),
            Event::Start(Tag::Emphasis) => out.push_str("\\emph{"),
            Event::End(TagEnd::Strong) | Event::End(TagEnd::Emphasis) => out.push('}'),
            Event::Start(Tag::Link { .. }) => {}
            Event::Text(t) => out.push_str(&tex_escape(&t)),
            Event::Code(t) => { out.push_str("\\texttt{"); out.push_str(&tex_escape(&t)); out.push('}'); }
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push_str("\\\\\n"),
            Event::Rule => out.push_str("\n\\noindent\\rule{\\linewidth}{0.4pt}\n"),
            Event::Start(Tag::Table(al)) => {
                in_table = true;
                cols = al.len().max(1);
                let w = format!("{:.3}", 0.96 / cols as f64);
                b.push_str(&format!("\\begin{{longtable}}{{{}}}\n\\hline\n", format!("p{{{w}\\linewidth}}").repeat(cols)));
            }
            Event::End(TagEnd::Table) => { b.push_str("\\end{longtable}\n"); in_table = false; }
            Event::Start(Tag::TableHead) | Event::Start(Tag::TableRow) => row.clear(),
            Event::Start(Tag::TableCell) => { cell.clear(); buf_target_cell = true; }
            Event::End(TagEnd::TableCell) => { buf_target_cell = false; row.push(std::mem::take(&mut cell)); }
            Event::End(TagEnd::TableHead) | Event::End(TagEnd::TableRow) => {
                while row.len() < cols { row.push(String::new()); }
                b.push_str(&row.join(" & "));
                b.push_str(" \\\\ \\hline\n");
            }
            _ => {}
        }
    }
    let _ = in_table;
    let polyglossia = if lang.starts_with("uk") { "\\setdefaultlanguage{ukrainian}\\setotherlanguage{english}" } else { "\\setdefaultlanguage[variant=british]{english}\\setotherlanguage{ukrainian}" };
    let font = if cfg!(windows) { "Cambria" } else { "DejaVu Serif" };
    format!(r"\documentclass[11pt,a4paper]{{article}}
\usepackage[margin=20mm]{{geometry}}
\usepackage{{fontspec}}
\setmainfont{{{font}}}
\usepackage{{polyglossia}}
{polyglossia}
\usepackage{{longtable}}
\usepackage{{enumitem}}\setlist{{itemsep=1pt,topsep=3pt}}
\usepackage[hidelinks]{{hyperref}}
\setlength{{\parindent}}{{0pt}}\setlength{{\parskip}}{{4pt}}
\pdfstringdefDisableCommands{{\def\\{{}}}}
\hypersetup{{pdftitle={{{}}}}}
\begin{{document}}
{b}
\end{{document}}
", tex_escape(title))
}

/// Шлях до XeLaTeX або LuaLaTeX, якщо встановлено.
pub fn find_latex() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let names: &[&str] = if cfg!(windows) { &["xelatex.exe", "lualatex.exe"] } else { &["xelatex", "lualatex"] };
    for n in names {
        if let Some(p) = std::env::split_paths(&path).map(|d| d.join(n)).find(|p| p.is_file()) {
            return Some(p);
        }
    }
    None
}

/// Microsoft Edge або Chrome для друку HTML у PDF.
pub fn find_browser() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        for base in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Some(b) = std::env::var_os(base) {
                let b = PathBuf::from(b);
                cands.push(b.join("Microsoft\\Edge\\Application\\msedge.exe"));
                cands.push(b.join("Google\\Chrome\\Application\\chrome.exe"));
            }
        }
    } else if let Some(path) = std::env::var_os("PATH") {
        for n in ["microsoft-edge", "google-chrome", "chromium", "chromium-browser"] {
            cands.extend(std::env::split_paths(&path).map(|d| d.join(n)));
        }
    }
    cands.into_iter().find(|p| p.is_file())
}

fn wait_child(mut child: std::process::Child, limit: Duration) -> Result<std::process::ExitStatus, String> {
    let t0 = Instant::now();
    loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(st);
        }
        if t0.elapsed() > limit {
            let _ = child.kill();
            return Err("timeout".into());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// HTML → PDF друком у браузері без вікна (окремий тимчасовий профіль, щоб не чіпати відкритий Edge).
pub fn html_to_pdf(html_path: &Path, pdf_path: &Path) -> Result<(), String> {
    let browser = find_browser().ok_or("Microsoft Edge / Chrome not found")?;
    let profile = std::env::temp_dir().join(format!("strila-pdf-{}", std::process::id()));
    let _ = std::fs::remove_file(pdf_path);
    let abs = std::fs::canonicalize(html_path).map_err(|e| e.to_string())?;
    let mut url = abs.to_string_lossy().replace('\\', "/");
    url = url.trim_start_matches("//?/").to_string();
    let url = if url.starts_with('/') { format!("file://{url}") } else { format!("file:///{url}") };
    let child = tools::command(&browser)
        .args(["--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check", "--disable-extensions",
               "--no-pdf-header-footer", "--no-sandbox"])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!("--print-to-pdf={}", pdf_path.display()))
        .arg(url)
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .spawn().map_err(|e| e.to_string())?;
    let st = wait_child(child, Duration::from_secs(90));
    let _ = std::fs::remove_dir_all(&profile);
    st?;
    if std::fs::metadata(pdf_path).map(|m| m.len() > 500).unwrap_or(false) { Ok(()) } else { Err("browser did not produce a PDF".into()) }
}

/// .tex → PDF через XeLaTeX/LuaLaTeX (двічі не потрібно: без змісту й посилань).
pub fn latex_to_pdf(tex_path: &Path) -> Result<PathBuf, String> {
    let latex = find_latex().ok_or("XeLaTeX/LuaLaTeX not found (install MiKTeX or TeX Live)")?;
    let dir = tex_path.parent().unwrap_or(Path::new("."));
    let child = tools::command(&latex)
        .args(["-interaction=nonstopmode", "-halt-on-error"])
        .arg(format!("-output-directory={}", dir.display()))
        .arg(tex_path)
        .current_dir(dir)
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .spawn().map_err(|e| e.to_string())?;
    let st = wait_child(child, Duration::from_secs(180))?;
    let pdf = tex_path.with_extension("pdf");
    let stem = tex_path.with_extension("");
    for ext in ["aux", "log", "out"] {
        if st.success() { let _ = std::fs::remove_file(stem.with_extension(ext)); }
    }
    if st.success() && pdf.is_file() { Ok(pdf) } else { Err(format!("LaTeX failed, see {}", stem.with_extension("log").display())) }
}

/// Зберігає Markdown-документ як .md, .txt і (за потреби) .pdf. `pdf_engine`: auto | latex | browser | none.
/// Повертає створені файли і, можливо, попередження щодо PDF.
pub fn save_document(md: &str, base: &Path, title: &str, lang: &str, pdf_engine: &str) -> (Vec<PathBuf>, Option<String>) {
    let mut files = vec![];
    let md_path = base.with_extension("md");
    if std::fs::write(&md_path, md).is_ok() { files.push(md_path); }
    let txt_path = base.with_extension("txt");
    if std::fs::write(&txt_path, to_plain(md)).is_ok() { files.push(txt_path); }
    if pdf_engine == "none" {
        return (files, None);
    }
    let pdf = base.with_extension("pdf");
    let use_latex = pdf_engine == "latex" || (pdf_engine == "auto" && find_latex().is_some());
    let mut warn = None;
    if use_latex {
        let tex = base.with_extension("tex");
        match std::fs::write(&tex, to_latex(md, title, lang)).map_err(|e| e.to_string()).and_then(|_| latex_to_pdf(&tex)) {
            Ok(p) => { files.push(p); return (files, None); }
            Err(e) => warn = Some(format!("LaTeX: {e}")),
        }
    }
    let html = base.with_extension("html");
    match std::fs::write(&html, to_html(md, title, lang)).map_err(|e| e.to_string()).and_then(|_| html_to_pdf(&html, &pdf)) {
        Ok(()) => { let _ = std::fs::remove_file(&html); files.push(pdf); }
        Err(e) => { files.push(html); warn = Some(format!("{}PDF: {e}", warn.map(|w| w + "; ").unwrap_or_default())); }
    }
    (files, warn)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MD: &str = "# Підсумок\n\nНарада **ACME** 10_12.\n\n## Рішення\n\n1. Перше\n2. Друге\n\n- пункт & 50%\n\n| A | B |\n|---|---|\n| 1 | 2 |\n";

    #[test]
    fn plain_text() {
        let t = to_plain(MD);
        assert!(t.starts_with("Підсумок\n\nНарада ACME 10_12.\n\nРішення\n\n1. Перше\n2. Друге\n"), "{t}");
        assert!(t.contains("• пункт & 50%"));
    }

    #[test]
    fn latex_escapes_and_structures() {
        let l = to_latex(MD, "Т_1", "uk");
        assert!(l.contains("\\section*{Підсумок}") && l.contains("\\textbf{ACME} 10\\_12."));
        assert!(l.contains("\\begin{enumerate}") && l.contains("пункт \\& 50\\%"));
        assert!(l.contains("\\begin{longtable}") && l.contains("1 & 2 \\\\ \\hline"));
        assert!(l.contains("\\setdefaultlanguage{ukrainian}"));
    }

    #[test]
    fn html_and_pdf_via_browser() {
        let h = to_html(MD, "Т", "uk");
        assert!(h.contains("<h1>Підсумок</h1>") && h.contains("<table>"));
        if find_browser().is_none() { return; }
        let dir = std::env::temp_dir().join(format!("strila-rep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (files, warn) = save_document(MD, &dir.join("summary"), "Підсумок", "uk", "browser");
        assert!(warn.is_none(), "{warn:?}");
        assert!(files.iter().any(|f| f.extension().is_some_and(|e| e == "pdf")), "{files:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
