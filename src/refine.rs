//! Розумна вичитка транскрипту і підсумки за допомогою Gemini 4.
//!
//! Вичитка у два проходи:
//! 1. Контекст: модель читає весь транскрипт разом з метаданими, контекстом користувача і глосарієм,
//!    за потреби перевіряє написання імен і термінів через Google Search і повертає список
//!    ймовірних помилок розпізнавання («почуто» → «правильно», причина, впевненість, джерело).
//! 2. Виправлення: транскрипт частинами по ~12 тис. символів, кожен сегмент повертається під своїм
//!    номером; змінюються лише помилки розпізнавання, формулювання мовців лишаються.

use crate::genai::{ApiError, Client};
use crate::transcribe::{hms, Transcript};
use regex::Regex;
use serde::Deserialize;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug)]
pub struct Opts {
    pub model: String,
    pub thinking: String,
    pub search: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SummaryKind {
    Short,
    Detailed,
}

#[derive(Debug, Default, Deserialize)]
pub struct Correction {
    #[serde(default)]
    pub heard: String,
    #[serde(default)]
    pub correct: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct ContextPass {
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub corrections: Vec<Correction>,
}

/// Перший JSON-об'єкт у тексті (модель може обгорнути його в ```json).
pub fn extract_json(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for (i, c) in s[start..].char_indices() {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[start..start + i + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Рядки «[n] текст» → мапа номер → текст.
pub fn parse_numbered(s: &str) -> HashMap<usize, String> {
    let re = Regex::new(r"^\s*\[(\d+)\]\s?(.*)$").unwrap();
    let mut m = HashMap::new();
    for l in s.lines() {
        if let Some(c) = re.captures(l) {
            if let Ok(n) = c[1].parse::<usize>() {
                m.insert(n, c[2].trim().to_string());
            }
        }
    }
    m
}

fn lang_name(code: &str) -> &'static str {
    match code.get(..2).unwrap_or("") {
        "uk" => "Ukrainian",
        "en" => "British English",
        "de" => "German",
        "pl" => "Polish",
        "fr" => "French",
        "es" => "Spanish",
        _ => "the language of the transcript",
    }
}

const CONTEXT_SYSTEM: &str = "You are an expert editor of automatic speech recognition (ASR) transcripts. \
You find words that the recogniser most likely misheard and establish what was actually said. \
You verify names of people, organisations, places, standards, products and technical terms against the context and, when available, Google Search. \
You never report the speakers' own grammar or style, only recognition errors.";

const FIX_SYSTEM: &str = "You correct ASR transcripts segment by segment. You fix only recognition errors: misheard words, \
names and terms, wrong homophones, broken numbers, punctuation and capitalisation. You never paraphrase, shorten, summarise, \
translate, merge or split segments, and you keep the speakers' wording, language and colloquialisms. If unsure, keep the original.";

fn context_prompt(tr: &Transcript, context: &str, vocab: &[String]) -> String {
    let mut s = String::new();
    if !context.trim().is_empty() {
        let _ = writeln!(s, "Context from the user and the source:\n<context>\n{}\n</context>\n", context.trim());
    }
    if !vocab.is_empty() {
        let _ = writeln!(s, "Known terminology:\n<terms>\n{}\n</terms>\n", vocab.join("; "));
    }
    let body: String = tr.numbered().chars().take(1_500_000).collect();
    let _ = writeln!(s, "Transcript \"{}\" (numbered segments, ASR output):\n<transcript>\n{body}</transcript>\n", tr.title);
    s.push_str("Task: list the words or phrases that were most likely misrecognised (names, organisations, places, acronyms, \
standards, technical terms, numbers that contradict the context, wrong homophones). Use the context, the terminology and Google Search \
to confirm correct spellings. Ignore filler words and the speakers' own grammar.\n\
Return ONLY one JSON object, no other text:\n\
{\"topic\": \"one sentence about what the recording is\", \"names\": [\"correctly spelled names and terms that occur\"], \
\"corrections\": [{\"heard\": \"text exactly as in the transcript\", \"correct\": \"corrected text\", \"reason\": \"short reason\", \
\"confidence\": \"high|medium|low\", \"source\": \"URL or empty\"}]}\n");
    s
}

fn fix_prompt(ctxp: &ContextPass, vocab: &[String], numbered_chunk: &str) -> String {
    let mut s = String::new();
    if !ctxp.topic.is_empty() {
        let _ = writeln!(s, "Topic: {}\n", ctxp.topic);
    }
    let sure: Vec<&Correction> = ctxp.corrections.iter().filter(|c| c.confidence != "low").collect();
    if !sure.is_empty() {
        s.push_str("Verified corrections (apply wherever the context fits):\n");
        for c in sure {
            let _ = writeln!(s, "- \"{}\" → \"{}\"", c.heard, c.correct);
        }
        s.push('\n');
    }
    if !ctxp.names.is_empty() {
        let _ = writeln!(s, "Correct spellings of names and terms: {}\n", ctxp.names.join("; "));
    }
    if !vocab.is_empty() {
        let _ = writeln!(s, "Terminology: {}\n", vocab.join("; "));
    }
    s.push_str("Return every segment below, in the same order, one per line, as `[n] corrected text`, without timestamps \
or speaker names. Keep segments that need no change exactly as they are.\n\nSegments:\n");
    s.push_str(numbered_chunk);
    s
}

/// Розумна вичитка. Повертає виправлений транскрипт, звіт Markdown і (вхідні, вихідні) токени.
pub fn proofread(client: &Client, o: &Opts, tr: &Transcript, context: &str, vocab: &[String],
                 progress: &dyn Fn(usize, usize), cancel: &AtomicBool) -> Result<(Transcript, String, (u64, u64)), ApiError> {
    let mut used = (0u64, 0u64);
    // 1. контекст і пошук
    let c = client.generate(&o.model, CONTEXT_SYSTEM, &context_prompt(tr, context, vocab), o.search, &o.thinking)?;
    used.0 += c.tokens_in;
    used.1 += c.tokens_out;
    let ctxp: ContextPass = extract_json(&c.text).and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    // 2. виправлення частинами
    let mut chunks: Vec<(usize, usize)> = vec![];
    let (mut from, mut len) = (0usize, 0usize);
    for (i, seg) in tr.segments.iter().enumerate() {
        len += seg.text.len() + 8;
        if len > 12_000 {
            chunks.push((from, i + 1));
            from = i + 1;
            len = 0;
        }
    }
    if from < tr.segments.len() {
        chunks.push((from, tr.segments.len()));
    }
    let mut out = tr.clone();
    let mut changed: Vec<(usize, String, String)> = vec![];
    let fast = if o.thinking.is_empty() { String::new() } else { "low".to_string() };
    for (k, (a, b)) in chunks.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(ApiError { status: 0, message: crate::i18n::t("trn.cancelled").into() });
        }
        progress(k + 1, chunks.len());
        let numbered: String = (*a..*b).map(|i| format!("[{i}] {}\n", tr.segments[i].text)).collect();
        let r = client.generate(&o.model, FIX_SYSTEM, &fix_prompt(&ctxp, vocab, &numbered), false, &fast)?;
        used.0 += r.tokens_in;
        used.1 += r.tokens_out;
        let m = parse_numbered(&r.text);
        for i in *a..*b {
            if let Some(t) = m.get(&i) {
                // захист від скорочень і вигадок: виправлений рядок не може бути радикально коротшим чи довшим
                let (ol, nl) = (tr.segments[i].text.chars().count() as f64, t.chars().count() as f64);
                if !t.is_empty() && nl > ol * 0.6 && nl < ol * 1.6 + 20.0 && *t != tr.segments[i].text {
                    changed.push((i, tr.segments[i].text.clone(), t.clone()));
                    out.segments[i].text = t.clone();
                }
            }
        }
    }
    // звіт
    let mut rep = format!("# {}\n\n", crate::i18n::t("trn.rep_title"));
    if !ctxp.topic.is_empty() {
        let _ = writeln!(rep, "{}\n", ctxp.topic);
    }
    let _ = writeln!(rep, "{}\n", crate::i18n::tf("trn.rep_stats", &[&changed.len(), &tr.segments.len()]));
    if !ctxp.corrections.is_empty() {
        let _ = writeln!(rep, "## {}\n\n| {} | {} | {} | {} |\n|---|---|---|---|", crate::i18n::t("trn.rep_found"),
                         crate::i18n::t("trn.rep_heard"), crate::i18n::t("trn.rep_correct"), crate::i18n::t("trn.rep_conf"), crate::i18n::t("trn.rep_why"));
        for c in &ctxp.corrections {
            let why = if c.source.is_empty() { c.reason.clone() } else { format!("{} ({})", c.reason, c.source) };
            let _ = writeln!(rep, "| {} | {} | {} | {} |", c.heard.replace('|', "/"), c.correct.replace('|', "/"), c.confidence, why.replace('|', "/"));
        }
        rep.push('\n');
    }
    if !c.sources.is_empty() {
        let _ = writeln!(rep, "## {}\n", crate::i18n::t("trn.rep_sources"));
        for (t, u) in &c.sources {
            let _ = writeln!(rep, "- [{}]({u})", if t.is_empty() { u } else { t });
        }
        rep.push('\n');
    }
    if !changed.is_empty() {
        let _ = writeln!(rep, "## {}\n", crate::i18n::t("trn.rep_changes"));
        for (i, a, b) in changed.iter().take(300) {
            let _ = writeln!(rep, "- `{}` {a}  \n  → {b}", hms(tr.segments[*i].start));
        }
    }
    Ok((out, rep, used))
}

fn style_rules(lang: &str) -> String {
    let mut s = format!("Write in {}. Plain, precise, factual prose for a busy reader.\n", lang_name(lang));
    s.push_str("Rules:\n\
- Every statement must be grounded in the transcript: who said or decided what, figures, dates, names. Do not invent or infer facts.\n\
- No filler, clichés or hype (for example: \"it is worth noting\", \"plays a key role\", \"in today's world\", \"not just X but Y\", \
\"варто зазначити\", \"важливо підкреслити\", \"відіграє ключову роль\", \"у сучасному світі\", \"не просто X, а Y\").\n\
- No em dashes; use commas, colons or full stops. No rhetorical questions, exclamation marks, emojis or motivational conclusions.\n\
- No generic sentences that would fit any meeting. No triads for rhythm. Short sentences.\n\
- Use lists only for parallel items (decisions, actions). Use Markdown headings (##) and lists, no tables unless asked.\n\
- If something in the recording is unclear, say so briefly instead of guessing.\n\
- Do not write a title line; start directly with the content.\n");
    if lang.starts_with("en") {
        s.push_str("- Use British spelling.\n");
    } else if lang.starts_with("uk") {
        s.push_str("- Use standard Ukrainian orthography and typographic quotes «».\n");
    }
    s
}

/// Підсумок у Markdown (із заголовком і рядком про джерело).
pub fn summarize(client: &Client, o: &Opts, tr: &Transcript, context: &str, kind: SummaryKind, lang: &str)
                 -> Result<(String, (u64, u64)), ApiError> {
    let lang = if lang == "auto" || lang.is_empty() { tr.language.as_str() } else { lang };
    let task = match kind {
        SummaryKind::Short => "Write a short summary: 5 to 10 bullet points with the substance (one or two sentences each), \
then the sections \"Decisions\" and \"Next steps\" (who does what, by when) if the recording contains them. At most 300 words.",
        SummaryKind::Detailed => "Write a detailed summary in chronological order, grouped by topic. Start each topic with a \
level-2 heading that includes the start time in brackets, e.g. \"## Route options (12:40)\". Under each topic: the positions and \
arguments of each speaker (use names if they are known, otherwise the speaker labels), figures, agreements and disagreements. \
Finish with the sections \"Decisions\", \"Action items\" (who, what, deadline) and \"Open questions\"; omit sections that would be empty. \
Translate section names into the output language.",
    };
    let mut user = String::new();
    if !context.trim().is_empty() {
        let _ = writeln!(user, "Context:\n<context>\n{}\n</context>\n", context.trim());
    }
    let body: String = tr.to_txt().chars().take(2_000_000).collect();
    let _ = writeln!(user, "Transcript \"{}\" ({}):\n<transcript>\n{body}</transcript>\n\n{task}", tr.title, hms(tr.duration_s));
    let r = client.generate(&o.model, &style_rules(lang), &user, false, &o.thinking)?;
    let head_key = if kind == SummaryKind::Short { "trn.sum_short" } else { "trn.sum_detailed" };
    let head = crate::i18n::t_lang(head_key, lang.starts_with("uk"));
    let mut md = format!("# {head}\n\n*{} · {}*\n\n", tr.title.replace('*', ""), hms(tr.duration_s));
    md.push_str(r.text.trim());
    md.push('\n');
    Ok((md, (r.tokens_in, r.tokens_out)))
}

/// Автоматична перевірка глосарія моделлю (режим без участі людини): звіряє переклади з транскриптом
/// і усталеною термінологією, виправляє помилки, прибирає зайве. Повертає новий файл у тому самому форматі
/// і кількість змінених рядків; якщо відповідь не схожа на глосарій, лишає файл як є.
pub fn review_glossary(client: &Client, model: &str, glossary: &str, sample: &str, src: &str, tgt: &str)
                       -> Result<(String, usize, (u64, u64)), String> {
    let ln = |c: &str| crate::dub::lang_name(c);
    let s: String = sample.chars().take(200_000).collect();
    let user = format!("You review a bilingual {} → {} glossary built from the transcript below, before it is used to translate and \
voice the video. Fix wrong or unidiomatic translations, wrong official names, inconsistent forms and acronyms that must stay \
untranslated; remove entries that are not real terms or do not occur in the text. Keep the exact file format: comment lines \
starting with #, the section header line in square brackets, one entry per line as `source = target`, or the source alone \
when it must stay unchanged. Return ONLY the full corrected file, no explanations.\n\n<glossary>\n{}\n</glossary>\n\n<transcript>\n{s}\n</transcript>",
        ln(src), ln(tgt), glossary.trim());
    let r = client.generate(model, "You are a senior terminologist and editor for professional interpreters.", &user, false, "medium")
        .map_err(|e| e.to_string())?;
    let out = r.text.trim().trim_start_matches("```text").trim_start_matches("```").trim_end_matches("```").trim().to_string();
    let entries = |t: &str| -> Vec<String> {
        t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('[')).map(String::from).collect()
    };
    let (old, new) = (entries(glossary), entries(&out));
    // захист від зламаної відповіді: потрібен заголовок розділу й не менше третини записів
    if !out.lines().any(|l| l.trim_start().starts_with("[glossary")) || new.len() * 3 < old.len() {
        return Ok((glossary.to_string(), 0, (r.tokens_in, r.tokens_out)));
    }
    let changed = new.iter().filter(|l| !old.contains(l)).count() + old.iter().filter(|l| !new.contains(l)).count();
    Ok((format!("{out}\n"), changed, (r.tokens_in, r.tokens_out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_json_from_fenced_text() {
        let s = "Here:\n```json\n{\"topic\":\"Tram line {meeting}\",\"names\":[\"Lviv\"],\"corrections\":[{\"heard\":\"North wind rail\",\"correct\":\"Northwind Rail\",\"confidence\":\"high\"}]}\n```";
        let j = extract_json(s).unwrap();
        let c: ContextPass = serde_json::from_str(j).unwrap();
        assert_eq!(c.topic, "Tram line {meeting}");
        assert_eq!(c.corrections[0].correct, "Northwind Rail");
    }

    #[test]
    fn parses_numbered_lines() {
        let m = parse_numbered("[0] Перший рядок\n[1]Другий\nшум\n  [12] Третій  ");
        assert_eq!(m.len(), 3);
        assert_eq!(m[&1], "Другий");
        assert_eq!(m[&12], "Третій");
    }

    #[test]
    fn prompts_contain_rules() {
        let tr = Transcript { title: "T".into(), segments: vec![crate::transcribe::Segment { text: "a".into(), ..Default::default() }], ..Default::default() };
        let p = context_prompt(&tr, "Tram line meeting", &["Northwind Rail".into()]);
        assert!(p.contains("<transcript>\n[0] 00:00 a") && p.contains("Return ONLY one JSON"));
        let r = style_rules("uk");
        assert!(r.contains("Ukrainian") && r.contains("No em dashes"));
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct GlossTerm {
    #[serde(default)]
    pub src: String,
    #[serde(default)]
    pub tgt: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Default, Deserialize)]
struct GlossOut {
    #[serde(default)]
    terms: Vec<GlossTerm>,
}

/// Створює глосарій теми (з пошуком Google за бажання) у форматі профілю STRILA.
/// `sample`: текст (транскрипт чи документ), з якого брати терміни; може бути порожнім.
#[allow(clippy::too_many_arguments)]
pub fn build_glossary(client: &Client, model: &str, topic: &str, src: &str, tgt: &str, sample: &str, search: bool, max_terms: usize)
                      -> Result<(String, usize, (u64, u64)), ApiError> {
    let ln = |c: &str| crate::dub::lang_name(c);
    let mut user = format!("Build a bilingual terminology glossary {} → {} for interpreters and subtitlers.\nTopic: {}\n\n",
                           ln(src), ln(tgt), topic.trim());
    if !sample.trim().is_empty() {
        let s: String = sample.chars().take(400_000).collect();
        let _ = writeln!(user, "Take the terms that actually occur in this text:\n<text>\n{s}\n</text>\n");
    }
    let _ = writeln!(user, "Requirements:\n- Up to {max_terms} entries: specialised terms, official names of organisations, laws, standards, \
programmes, job titles, acronyms (with their expansion), and names of people that must be spelled correctly.\n\
- Use the established official translations used by the relevant organisations and authorities (verify with Google Search when unsure); \
do not coin translations when an official one exists.\n\
- Acronyms and names that must stay untranslated: put the same text in both columns.\n\
- Return ONLY one JSON object: {{\"terms\": [{{\"src\": \"source term\", \"tgt\": \"target term\", \"note\": \"very short note or source, optional\"}}]}}");
    let r = client.generate(model, "You are a terminologist preparing glossaries for professional interpreters.", &user, search, "medium")?;
    let parsed: GlossOut = extract_json(&r.text).and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    let mut f = format!("# STRILA glossary: {}\n# {} · {} · {} → {}\n# Перевірте терміни перед важливою зустріччю. Check the terms before an important meeting.\n",
                        topic.trim().replace('\n', " "), chrono::Local::now().format("%d.%m.%Y"), model, src.to_uppercase(), tgt.to_uppercase());
    for (t, u) in r.sources.iter().take(20) {
        let _ = writeln!(f, "# {}: {u}", if t.is_empty() { "source" } else { t });
    }
    let _ = writeln!(f, "\n[glossary {src}-{tgt}]");
    let mut n = 0;
    for t in parsed.terms.iter().filter(|t| !t.src.trim().is_empty()) {
        let clean = |s: &str| s.replace(['=', '\t', '\n'], " ").trim().to_string();
        let (a, b) = (clean(&t.src), clean(&t.tgt));
        if b.is_empty() || a == b {
            let _ = writeln!(f, "{a}");
        } else {
            let _ = writeln!(f, "{a} = {b}");
        }
        n += 1;
    }
    Ok((f, n, (r.tokens_in, r.tokens_out)))
}
