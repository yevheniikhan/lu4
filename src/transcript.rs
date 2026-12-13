//! Рядки субтитрів із потокового тексту; збереження всього діалогу (TXT/JSONL наживо, HTML/MD/SRT/CSV експорт).
use crate::i18n::{t, tf};
use chrono::{Local, TimeZone};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub fn now_unix() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Перетворює Instant у час Unix (секунди).
pub fn instant_to_unix(i: Instant) -> f64 {
    now_unix() - Instant::now().saturating_duration_since(i).as_secs_f64()
}

fn sent_end() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r#"[.!?…]+["»”')\]]*\s+"#).unwrap())
}

fn norm(s: &str) -> String {
    let s = s.replace(['\n', '\r', '\t'], " ");
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;
    for c in s.chars() {
        if c == ' ' {
            if !prev_space {
                out.push(c);
            }
            prev_space = true;
        } else {
            out.push(c);
            prev_space = false;
        }
    }
    out
}

pub struct FinishedLine {
    pub text: String,
    pub start: Instant,
    pub end: Instant,
}

pub struct LineAssembler {
    pub max_chars: usize,
    pub min_chars: usize,
    pub timeout_s: f64,
    current: String,
    volatile: String,
    start: Option<Instant>,
    last: Instant,
}

impl LineAssembler {
    pub fn new(max_chars: usize, timeout_s: f64) -> Self {
        Self { max_chars: max_chars.max(30), min_chars: 25, timeout_s, current: String::new(), volatile: String::new(),
               start: None, last: Instant::now() }
    }

    fn emit(&mut self, line: String, out: &mut Vec<FinishedLine>) {
        let now = Instant::now();
        let l = line.trim().to_string();
        if !l.is_empty() {
            out.push(FinishedLine { text: l, start: self.start.unwrap_or(now), end: now });
        }
        self.start = if self.current.trim().is_empty() { None } else { Some(now) };
    }

    pub fn add(&mut self, text: &str) -> Vec<FinishedLine> {
        let mut out = Vec::new();
        if text.is_empty() {
            return out;
        }
        let now = Instant::now();
        if self.start.is_none() && !text.trim().is_empty() {
            self.start = Some(now);
        }
        self.last = now;
        self.current = norm(&format!("{}{}", self.current, text));
        loop {
            let found = sent_end().find_iter(&self.current).find(|m| m.end() >= self.min_chars).map(|m| m.end());
            if let Some(end) = found {
                let line: String = self.current[..end].to_string();
                self.current = self.current[end..].trim_start().to_string();
                self.emit(line, &mut out);
                continue;
            }
            if self.current.chars().count() > self.max_chars {
                let chars: Vec<char> = self.current.chars().collect();
                let head: String = chars[..self.max_chars].iter().collect();
                let cut = head.rfind(' ').filter(|&c| c >= head.len() / 2).unwrap_or(head.len());
                let line = self.current[..cut].to_string();
                self.current = self.current[cut..].trim_start().to_string();
                self.emit(line, &mut out);
                continue;
            }
            break;
        }
        out
    }

    pub fn set_volatile(&mut self, text: &str) {
        self.volatile = norm(text);
        if !self.volatile.trim().is_empty() {
            self.last = Instant::now();
            if self.start.is_none() {
                self.start = Some(self.last);
            }
        }
    }

    pub fn flush(&mut self) -> Vec<FinishedLine> {
        let mut out = Vec::new();
        if !self.current.trim().is_empty() {
            let line = std::mem::take(&mut self.current);
            self.emit(line, &mut out);
        }
        self.current.clear();
        self.start = None;
        out
    }

    pub fn tick(&mut self) -> Vec<FinishedLine> {
        if !self.current.trim().is_empty() && self.volatile.trim().is_empty()
            && self.last.elapsed().as_secs_f64() > self.timeout_s {
            return self.flush();
        }
        Vec::new()
    }

    pub fn preview(&self) -> String {
        if self.volatile.is_empty() {
            self.current.trim().to_string()
        } else {
            norm(format!("{} {}", self.current, self.volatile).trim())
        }
    }
}

// ------------------------------------------------------------------ діалог
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Event,
    Original,
    Translation,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub kind: Kind,
    pub lang: String,
    pub text: String,
    pub start: f64,
    pub end: f64,
    pub dir: String,
}

pub struct Row {
    pub start: f64,
    pub event: Option<String>,
    pub dir: String,
    pub src: Vec<String>,
    pub tgt: Vec<String>,
    pub src_lang: String,
    pub tgt_lang: String,
}

fn hms(ts: f64) -> String {
    Local.timestamp_opt(ts as i64, 0).single().map(|d| d.format("%H:%M:%S").to_string()).unwrap_or_default()
}

fn srt_time(t: f64) -> String {
    let t = t.max(0.0);
    let ms_total = (t * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02},{:03}", ms_total / 3_600_000, ms_total / 60_000 % 60, ms_total / 1000 % 60, ms_total % 1000)
}

pub struct DialogueStore {
    pub root: PathBuf,
    pub folder: Option<PathBuf>,
    pub entries: Vec<Entry>,
    pub t0: f64,
    pub sessions: u32,
    pub cost: f64,
    txt: Option<File>,
    jsonl: Option<File>,
}

impl DialogueStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), folder: None, entries: Vec::new(), t0: 0.0, sessions: 0, cost: 0.0, txt: None, jsonl: None }
    }

    pub fn ensure(&mut self) -> std::io::Result<PathBuf> {
        if let Some(f) = &self.folder {
            return Ok(f.clone());
        }
        let stamp = Local::now().format("%Y-%m-%d_%H-%M-%S");
        let folder = self.root.join(format!("Dialogue_{stamp}"));
        std::fs::create_dir_all(&folder)?;
        self.t0 = now_unix();
        let mut txt = OpenOptions::new().create(true).append(true).open(folder.join("dialogue.txt"))?;
        writeln!(txt, "{}\n", tf("exp.title", &[&Local::now().format("%d.%m.%Y %H:%M")]))?;
        self.txt = Some(txt);
        self.jsonl = Some(OpenOptions::new().create(true).append(true).open(folder.join("dialogue.jsonl"))?);
        self.folder = Some(folder.clone());
        Ok(folder)
    }

    pub fn is_empty(&self) -> bool {
        !self.entries.iter().any(|e| e.kind != Kind::Event)
    }

    fn write(&mut self, e: Entry) {
        if let Some(f) = self.jsonl.as_mut() {
            let _ = writeln!(f, "{}", serde_json::to_string(&e).unwrap_or_default());
            let _ = f.flush();
        }
        if let Some(f) = self.txt.as_mut() {
            let _ = match e.kind {
                Kind::Event => writeln!(f, "\n· {} {} ·", hms(e.start), e.text),
                _ => writeln!(f, "[{}] {:<3} {}", hms(e.start), e.lang.to_uppercase(), e.text),
            };
            let _ = f.flush();
        }
        self.entries.push(e);
    }

    pub fn event(&mut self, text: String, dir: &str) {
        let _ = self.ensure();
        let n = now_unix();
        self.write(Entry { kind: Kind::Event, lang: String::new(), text, start: n, end: n, dir: dir.to_string() });
    }

    pub fn session_start(&mut self, src: &str, tgt: &str) -> u32 {
        let _ = self.ensure();
        self.sessions += 1;
        let n = self.sessions;
        self.event(tf("exp.session", &[&n, &src.to_uppercase(), &tgt.to_uppercase()]), &format!("{src}>{tgt}"));
        n
    }

    pub fn session_end(&mut self, n: u32, cost: f64, duration_s: f64, reconnects: u32) {
        self.cost += cost;
        let total = self.cost;
        self.event(tf("exp.session_end", &[&n, &format!("{:.1}", duration_s / 60.0), &reconnects,
                                           &format!("{cost:.3}"), &format!("{total:.3}")]), "");
    }

    pub fn add(&mut self, original: bool, lang: &str, text: &str, start: f64, end: f64, dir: &str) {
        let _ = self.ensure();
        self.write(Entry {
            kind: if original { Kind::Original } else { Kind::Translation },
            lang: lang.into(), text: text.into(), start, end: end.max(start + 0.8), dir: dir.into(),
        });
    }

    /// Діалог як транскрипт для вичитки й підсумків: оригінальні фрази обох напрямків у часовому порядку,
    /// «мовець» = мова фрази. Переклади не входять: підсумок робиться з того, що сказали люди.
    pub fn to_transcript(&self, title: &str) -> crate::transcribe::Transcript {
        let mut es: Vec<&Entry> = self.entries.iter().filter(|e| e.kind == Kind::Original && !e.text.trim().is_empty()).collect();
        es.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        let t0 = if self.t0 > 0.0 { self.t0 } else { es.first().map(|e| e.start).unwrap_or(0.0) };
        let segments: Vec<crate::transcribe::Segment> = es.iter().map(|e| crate::transcribe::Segment {
            start: (e.start - t0).max(0.0), end: (e.end - t0).max(0.0), speaker: e.lang.to_uppercase(), text: e.text.trim().to_string(),
        }).collect();
        let duration_s = segments.last().map(|s| s.end).unwrap_or(0.0);
        crate::transcribe::Transcript { title: title.to_string(), source: self.folder.as_ref().map(|f| f.display().to_string()).unwrap_or_default(),
                                        language: String::new(), duration_s, timed: true, segments }
    }

    pub fn translated_lines(&self) -> usize {
        self.entries.iter().filter(|e| e.kind == Kind::Translation).count()
    }

    /// Пари «оригінал ↔ переклад» у хронологічному порядку.
    pub fn rows(&self) -> Vec<Row> {
        let mut es: Vec<&Entry> = self.entries.iter().collect();
        es.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        let mut rows: Vec<Row> = Vec::new();
        let mut cur: Option<usize> = None;
        for e in es {
            match e.kind {
                Kind::Event => {
                    rows.push(Row { start: e.start, event: Some(e.text.clone()), dir: String::new(), src: vec![], tgt: vec![],
                                    src_lang: String::new(), tgt_lang: String::new() });
                    cur = None;
                }
                Kind::Original => {
                    let new = match cur { None => true, Some(i) => !rows[i].tgt.is_empty() || rows[i].dir != e.dir };
                    if new {
                        rows.push(Row { start: e.start, event: None, dir: e.dir.clone(), src: vec![], tgt: vec![],
                                        src_lang: e.lang.clone(), tgt_lang: String::new() });
                        cur = Some(rows.len() - 1);
                    }
                    let i = cur.unwrap();
                    rows[i].src.push(e.text.clone());
                    if rows[i].src_lang.is_empty() { rows[i].src_lang = e.lang.clone(); }
                }
                Kind::Translation => {
                    let new = match cur { None => true, Some(i) => rows[i].dir != e.dir };
                    if new {
                        rows.push(Row { start: e.start, event: None, dir: e.dir.clone(), src: vec![], tgt: vec![],
                                        src_lang: String::new(), tgt_lang: String::new() });
                        cur = Some(rows.len() - 1);
                    }
                    let i = cur.unwrap();
                    rows[i].tgt.push(e.text.clone());
                    rows[i].tgt_lang = e.lang.clone();
                }
            }
        }
        rows
    }

    pub fn export_all(&self, formats: &str) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let Some(folder) = self.folder.clone() else { return out };
        if self.is_empty() {
            return out;
        }
        for f in formats.split(',').map(|s| s.trim()) {
            match f {
                "html" | "md" | "csv" => {
                    if let Ok(p) = self.export(&folder.join(format!("dialogue.{f}"))) { out.push(p) }
                }
                "srt" => {
                    for (kind, name) in [(Kind::Original, "original.srt"), (Kind::Translation, "translation.srt")] {
                        let p = folder.join(name);
                        if self.write_srt(&p, kind).is_ok() { out.push(p) }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn write_srt(&self, path: &Path, kind: Kind) -> std::io::Result<()> {
        let mut f = File::create(path)?;
        for (i, e) in self.entries.iter().filter(|e| e.kind == kind).enumerate() {
            writeln!(f, "{}\n{} --> {}\n{}\n", i + 1, srt_time(e.start - self.t0), srt_time(e.end - self.t0), e.text)?;
        }
        Ok(())
    }

    fn title(&self) -> String {
        let ts = if self.t0 > 0.0 { self.t0 } else { now_unix() };
        tf("exp.title", &[&Local.timestamp_opt(ts as i64, 0).single().map(|d| d.format("%d.%m.%Y %H:%M").to_string()).unwrap_or_default()])
    }

    pub fn export(&self, path: &Path) -> std::io::Result<PathBuf> {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("txt").to_lowercase();
        let rows = self.rows();
        let title = self.title();
        let mut f = File::create(path)?;
        match ext.as_str() {
            "html" | "htm" => f.write_all(self.html(&title, &rows).as_bytes())?,
            "md" => {
                writeln!(f, "# {title}\n")?;
                for r in &rows {
                    if let Some(ev) = &r.event {
                        writeln!(f, "\n**{} · {}**\n", hms(r.start), ev)?;
                        continue;
                    }
                    writeln!(f, "`{}`  ", hms(r.start))?;
                    if !r.src.is_empty() { writeln!(f, "**{}:** {}  ", r.src_lang.to_uppercase(), r.src.join(" "))?; }
                    if !r.tgt.is_empty() { writeln!(f, "**{}:** {}", r.tgt_lang.to_uppercase(), r.tgt.join(" "))?; }
                    writeln!(f)?;
                }
            }
            "csv" => {
                f.write_all(b"\xEF\xBB\xBF")?;
                let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
                writeln!(f, "{}", [t("exp.time"), "Direction", "Lang", t("col.original"), "Lang", t("col.translation")]
                    .iter().map(|s| q(s)).collect::<Vec<_>>().join(","))?;
                for r in &rows {
                    if let Some(ev) = &r.event {
                        writeln!(f, "{},,,{},,", q(&hms(r.start)), q(ev))?;
                    } else {
                        writeln!(f, "{},{},{},{},{},{}", q(&hms(r.start)), q(&r.dir.replace('>', "→")), q(&r.src_lang),
                                 q(&r.src.join(" ")), q(&r.tgt_lang), q(&r.tgt.join(" ")))?;
                    }
                }
            }
            "srt" => {
                drop(f);
                self.write_srt(path, Kind::Translation)?;
            }
            _ => {
                writeln!(f, "{title}\n")?;
                for r in &rows {
                    if let Some(ev) = &r.event {
                        writeln!(f, "\n· {} {} ·\n", hms(r.start), ev)?;
                        continue;
                    }
                    if !r.src.is_empty() { writeln!(f, "[{}] {}: {}", hms(r.start), r.src_lang.to_uppercase(), r.src.join(" "))?; }
                    if !r.tgt.is_empty() { writeln!(f, "{}{}: {}", " ".repeat(11), r.tgt_lang.to_uppercase(), r.tgt.join(" "))?; }
                    writeln!(f)?;
                }
            }
        }
        Ok(path.to_path_buf())
    }

    fn html(&self, title: &str, rows: &[Row]) -> String {
        let e = |s: &str| html_escape::encode_text(s).to_string();
        let mut body = String::new();
        for r in rows {
            if let Some(ev) = &r.event {
                body += &format!("<tr class=\"ev\"><td class=\"t\">{}</td><td colspan=\"2\">{}</td></tr>\n", hms(r.start), e(ev));
            } else {
                let cls = if r.dir.starts_with(&format!("{}>", r.tgt_lang)) || r.dir.ends_with(">en") { "rev" } else { "fwd" };
                body += &format!("<tr class=\"{cls}\"><td class=\"t\">{}</td><td><span class=\"l\">{}</span>{}</td><td><span class=\"l\">{}</span>{}</td></tr>\n",
                                 hms(r.start), e(&r.src_lang.to_uppercase()), e(&r.src.join(" ")),
                                 e(&r.tgt_lang.to_uppercase()), e(&r.tgt.join(" ")));
            }
        }
        let meta = tf("exp.meta", &[&self.sessions, &format!("{:.3}", self.cost)]);
        format!(r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>{title}</title>
<style>
body{{font-family:Segoe UI,Arial,sans-serif;margin:28px auto;max-width:1100px;color:#1f2937;background:#fafafa}}
h1{{font-size:22px;margin-bottom:4px}} .meta{{color:#6b7280;margin-bottom:18px;font-size:13px}}
table{{border-collapse:collapse;width:100%;background:#fff;border-radius:10px;overflow:hidden;box-shadow:0 1px 3px #0001}}
td,th{{vertical-align:top;padding:9px 12px;border-bottom:1px solid #eef0f3;line-height:1.5;text-align:left}}
th{{background:#f3f4f6;font-size:13px;color:#4b5563}}
td.t{{color:#9ca3af;font:12px Consolas,monospace;white-space:nowrap;width:70px}}
tr.ev td{{background:#f8fafc;color:#475569;font-weight:600;font-size:13px}}
tr.rev td:nth-child(2){{border-left:3px solid #ea580c}} tr.fwd td:nth-child(2){{border-left:3px solid #2563eb}}
.l{{display:inline-block;min-width:26px;font-size:11px;font-weight:700;color:#94a3b8;margin-right:6px}}
@media print{{body{{background:#fff}} tr{{page-break-inside:avoid}}}}
</style></head><body><h1>{title}</h1><div class="meta">{meta}</div>
<table><tr><th>{}</th><th>{}</th><th>{}</th></tr>
{body}</table></body></html>"#, t("exp.time"), t("col.original"), t("col.translation"), title = e(title), meta = e(&meta))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assembler_splits() {
        let mut a = LineAssembler::new(60, 2.0);
        let mut out = Vec::new();
        for f in [" Добрий", " день,", " колеги.", " Сьогодні", " ми", " говоримо", " про"] {
            out.extend(a.add(f));
        }
        assert_eq!(out.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), vec!["Добрий день, колеги."]);
        assert_eq!(a.preview(), "Сьогодні ми говоримо про");
        a.set_volatile("міську");
        assert!(a.preview().ends_with("про міську"));
        let long = a.add(&"слово ".repeat(40));
        assert!(long.iter().all(|l| l.text.chars().count() <= 60));
        assert!(!a.flush().is_empty() || a.preview().is_empty());
    }

    #[test]
    fn dialogue_pairs_and_exports() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let dir = std::env::temp_dir().join(format!("strila_test_{}", std::process::id()));
        let mut d = DialogueStore::new(&dir);
        let mut tm = now_unix();
        let mut add = |d: &mut DialogueStore, orig: bool, lang: &str, text: &str, dirn: &str| {
            tm += 1.0;
            d.add(orig, lang, text, tm, tm + 1.0, dirn);
        };
        d.session_start("en", "uk");
        d.entries.last_mut().unwrap().start -= 100.0;
        add(&mut d, true, "en", "Good morning, colleagues.", "en>uk");
        add(&mut d, false, "uk", "Доброго ранку, колеги.", "en>uk");
        add(&mut d, true, "en", "Let us begin.", "en>uk");
        add(&mut d, false, "uk", "Почнімо.", "en>uk");
        add(&mut d, true, "uk", "Дякую за запрошення.", "uk>en");
        add(&mut d, false, "en", "Thank you for the invitation.", "uk>en");
        let rows: Vec<_> = d.rows().into_iter().filter(|r| r.event.is_none()).collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].tgt, vec!["Доброго ранку, колеги."]);
        assert_eq!(rows[2].dir, "uk>en");
        let n = d.sessions;
        d.session_end(n, 0.12, 60.0, 0);
        let files = d.export_all("html,md,srt,csv");
        assert_eq!(files.len(), 5, "{files:?}");
        let html = std::fs::read_to_string(d.folder.as_ref().unwrap().join("dialogue.html")).unwrap();
        assert!(html.contains("Почнімо.") && html.contains("Thank you for the invitation."));
        let jl = std::fs::read_to_string(d.folder.as_ref().unwrap().join("dialogue.jsonl")).unwrap();
        assert_eq!(jl.lines().count(), 8);
        let _ = std::fs::remove_dir_all(dir);
    }
}
