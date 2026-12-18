//! Рецензовані субтитри: друга модель вичитує щойно розпізнані фрази з урахуванням попереднього тексту,
//! теми й термінів (і за потреби пошуку Google), виправляє неправильно почуті слова й віддає виправлені
//! фрази з невеликим запізненням. Зміст не переказує й не скорочує: лише усуває помилки розпізнавання.

use crate::genai::Client;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Opts {
    pub key: String,
    pub model: String,
    pub search: bool,
    /// найбільше запізнення до вичитки, с
    pub delay_s: f32,
}

/// Виправлена фраза: канал, текст, мова, перелік виправлень «було → стало».
pub type OnOut = Arc<dyn Fn(usize, String, String, Vec<(String, String)>) + Send + Sync>;
/// Оновлений автоглосарій (тема й терміни, знайдені за контекстом).
pub type OnGlossary = Arc<dyn Fn(String) + Send + Sync>;

/// Скільки нового вичитаного тексту між оновленнями автоглосарія, знаків.
const GLOSSARY_EVERY: usize = 1200;

const GLOSSARY_SYSTEM: &str = "From this live speech transcript, identify the topic and the key terms a captioner must spell correctly: names of people and organisations, technical terms, acronyms, product and place names. Correct obvious recognition errors in them, using Google Search for unfamiliar names and terms. Keep the transcript's language. Answer with JSON only: {\"topic\": \"one short line\", \"terms\": [\"up to 40 terms with correct spelling\"]}";

/// Розбір автоглосарія: «Тема: …» і перелік термінів.
pub fn parse_glossary(text: &str) -> Option<String> {
    let t = text.trim();
    let v: Value = serde_json::from_str(&t[t.find('{')?..=t.rfind('}')?]).ok()?;
    let topic = v.get("topic").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let terms: Vec<String> = v.get("terms")?.as_array()?.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty()).take(40).collect();
    if topic.is_empty() && terms.is_empty() { return None; }
    Some(format!("{}{}", if topic.is_empty() { String::new() } else { format!("Тема / topic: {topic}\n") }, terms.join(", ")))
}

struct In {
    ch: usize,
    text: String,
    lang: String,
}

pub struct Reviewer {
    tx: Sender<In>,
}

const SYSTEM: &str = "You proofread live speech-recognition captions. The recogniser often mishears names, terms, \
numbers and similar-sounding words, or writes a word in the wrong language. Fix only such recognition errors, using \
the earlier text and the topic and terms given. \
Do not paraphrase, summarise, shorten, translate or add anything; keep the speaker's wording, word order and language. \
If a line is already correct, return it unchanged. Fix obvious punctuation and capitalisation. \
Answer with JSON only: {\"lines\": [one corrected string per input line, same count and order], \
\"fixes\": [{\"from\": \"misheard words\", \"to\": \"corrected words\"}]}";

/// Розбір відповіді: JSON (можливо, в огорожі ```), рівно `n` рядків.
pub fn parse_reply(text: &str, n: usize) -> Option<(Vec<String>, Vec<(String, String)>)> {
    let t = text.trim();
    let start = t.find('{')?;
    let end = t.rfind('}')?;
    let v: Value = serde_json::from_str(&t[start..=end]).ok()?;
    let lines: Vec<String> = v.get("lines")?.as_array()?.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).collect();
    if lines.len() != n || lines.iter().any(|l| l.is_empty()) {
        return None;
    }
    let fixes = v.get("fixes").and_then(|f| f.as_array()).map(|a| {
        a.iter().filter_map(|x| Some((x.get("from")?.as_str()?.to_string(), x.get("to")?.as_str()?.to_string())))
            .filter(|(a, b)| a != b).collect()
    }).unwrap_or_default();
    Some((lines, fixes))
}

pub fn prompt(history: &str, hints: &str, lang: &str, lines: &[String]) -> String {
    let mut p = String::new();
    p.push_str(&format!("Language of the captions: {}.\n", crate::langs::english(lang)));
    if !hints.trim().is_empty() {
        p.push_str(&format!("Topic, names and terms (trust these spellings):\n{}\n\n", hints.trim()));
    }
    if !history.trim().is_empty() {
        p.push_str(&format!("Earlier text, already corrected (context only, do not return it):\n{}\n\n", history.trim()));
    }
    p.push_str("Lines to correct:\n");
    for (i, l) in lines.iter().enumerate() {
        p.push_str(&format!("{}. {}\n", i + 1, l));
    }
    p
}

/// Скільки чекати на вичитку пачки; далі показуємо як розпізнано, щоб субтитри не відставали.
const REVIEW_TIMEOUT: Duration = Duration::from_secs(9);

/// Пачка, що вичитується: канал, рядки, коли надіслано, куди прийде відповідь.
struct Flight {
    lines: Vec<String>,
    sent: Instant,
    rx: mpsc::Receiver<Option<(Vec<String>, Vec<(String, String)>)>>,
}

impl Reviewer {
    /// `hints`: свої терміни користувача, спільні з інтерфейсом (зміна не перезапускає рецензента).
    pub fn start(o: Opts, hints: Arc<Mutex<String>>, out: OnOut, on_glossary: Option<OnGlossary>) -> Self {
        let (tx, rx) = mpsc::channel::<In>();
        std::thread::Builder::new().name("review".into()).spawn(move || {
            // по каналу: фрази, що чекають, коли надійшла перша, мова, вичитаний контекст
            let mut pend: [Vec<String>; 2] = [vec![], vec![]];
            let mut since: [Option<Instant>; 2] = [None, None];
            let mut lang: [String; 2] = [String::new(), String::new()];
            let mut hist: [String; 2] = [String::new(), String::new()];
            // пачки в роботі: кілька одночасно, а показ строго по черзі
            let mut flights: [VecDeque<Flight>; 2] = [VecDeque::new(), VecDeque::new()];
            let delay = Duration::from_secs_f32(o.delay_s.clamp(2.0, 30.0));
            // автоглосарій: тема й терміни за контекстом; оновлюється окремим потоком, не затримуючи показ
            let auto = Arc::new(Mutex::new(String::new()));
            let gloss_busy = Arc::new(AtomicBool::new(false));
            let mut since_gloss = [0usize; 2];
            let mut closed = false;
            loop {
                if !closed {
                    match rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(m) => {
                            let i = m.ch.min(1);
                            if pend[i].is_empty() { since[i] = Some(Instant::now()); }
                            pend[i].push(m.text);
                            if !m.lang.is_empty() { lang[i] = m.lang; }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => closed = true,
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(100));
                }
                for i in 0..2 {
                    // 1) нова пачка: досить тексту або минув час очікування
                    if !pend[i].is_empty() {
                        let chars: usize = pend[i].iter().map(|l| l.chars().count()).sum();
                        let old = since[i].map(|t| t.elapsed() >= delay).unwrap_or(false);
                        if closed || old || chars >= 320 || pend[i].len() >= 6 {
                            let lines = std::mem::take(&mut pend[i]);
                            since[i] = None;
                            let user = hints.lock().unwrap().clone();
                            let a = auto.lock().unwrap().clone();
                            let h = format!("{}\n{}", user.trim(), a).trim().to_string();
                            let p = prompt(&hist[i], &h, &lang[i], &lines);
                            let (rtx, rrx) = mpsc::channel();
                            let (key, model, n) = (o.key.clone(), o.model.clone(), lines.len());
                            // вичитка без пошуку: швидко; пошук робить автоглосарій у фоні
                            std::thread::spawn(move || {
                                let r = Client::new(&key).generate(&model, SYSTEM, &p, false, "low").ok().and_then(|g| {
                                    crate::costs::add(crate::costs::tokens(&model, g.tokens_in, g.tokens_out));
                                    parse_reply(&g.text, n)
                                });
                                let _ = rtx.send(r);
                            });
                            flights[i].push_back(Flight { lines, sent: Instant::now(), rx: rrx });
                        }
                    }
                    // 2) показ готових пачок по черзі; та, що не встигла, іде як розпізнано
                    while let Some(f) = flights[i].front() {
                        let res = match f.rx.try_recv() {
                            Ok(r) => r,
                            Err(mpsc::TryRecvError::Empty) if f.sent.elapsed() < REVIEW_TIMEOUT => break,
                            _ => None,
                        };
                        let f = flights[i].pop_front().unwrap();
                        let (fixed, fixes) = res.unwrap_or_else(|| {
                            log::warn!("review: no reply in time, captions shown as recognised");
                            (f.lines.clone(), vec![])
                        });
                        for (k, l) in fixed.iter().enumerate() {
                            let mine: Vec<(String, String)> = if k == 0 { fixes.clone() } else { vec![] };
                            out(i, l.clone(), lang[i].clone(), mine);
                        }
                        hist[i].push(' ');
                        hist[i].push_str(&fixed.join(" "));
                        let n = hist[i].chars().count();
                        if n > 1500 { hist[i] = hist[i].chars().skip(n - 1500).collect(); }
                        since_gloss[i] += fixed.iter().map(|l| l.chars().count()).sum::<usize>();
                        if let Some(cb) = &on_glossary {
                            if since_gloss[i] >= GLOSSARY_EVERY && !gloss_busy.swap(true, Ordering::SeqCst) {
                                since_gloss[i] = 0;
                                let known = auto.lock().unwrap().clone();
                                let q = format!("Known so far (keep, extend, correct):\n{}\n\nTranscript ({}):\n{}", known,
                                                crate::langs::english(&lang[i]), hist[i]);
                                let (key, model, search) = (o.key.clone(), o.model.clone(), o.search);
                                let (auto, busy, cb) = (auto.clone(), gloss_busy.clone(), cb.clone());
                                std::thread::spawn(move || {
                                    if let Ok(g) = Client::new(&key).generate(&model, GLOSSARY_SYSTEM, &q, search, "low") {
                                        crate::costs::add(crate::costs::tokens(&model, g.tokens_in, g.tokens_out));
                                        if let Some(gl) = parse_glossary(&g.text) {
                                            *auto.lock().unwrap() = gl.clone();
                                            cb(gl);
                                        }
                                    }
                                    busy.store(false, Ordering::SeqCst);
                                });
                            }
                        }
                    }
                }
                if closed && pend.iter().all(|p| p.is_empty()) && flights.iter().all(|f| f.is_empty()) { return; }
            }
        }).ok();
        Self { tx }
    }

    pub fn push(&self, ch: usize, text: &str, lang: &str) {
        if !text.trim().is_empty() {
            let _ = self.tx.send(In { ch, text: text.trim().to_string(), lang: lang.to_string() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reply_with_fence_and_checks_count() {
        let r = "```json\n{\"lines\": [\"Про це вже Марко тут наголошував.\", \"Знає, що це чиїсь дані.\"], \
                 \"fixes\": [{\"from\": \"марка\", \"to\": \"Марко\"}, {\"from\": \"x\", \"to\": \"x\"}]}\n```";
        let (l, f) = parse_reply(r, 2).unwrap();
        assert_eq!(l[0], "Про це вже Марко тут наголошував.");
        assert_eq!(f, vec![("марка".to_string(), "Марко".to_string())]);
        assert!(parse_reply(r, 3).is_none());
        assert!(parse_reply("no json", 1).is_none());
    }

    #[test]
    fn parses_glossary() {
        let g = parse_glossary("{\"topic\": \"астрономія\", \"terms\": [\"Хаббл\", \"JWST\", \"\"]}").unwrap();
        assert_eq!(g, "Тема / topic: астрономія\nХаббл, JWST");
        assert!(parse_glossary("{\"topic\": \"\", \"terms\": []}").is_none());
    }

    #[test]
    fn prompt_has_hints_history_and_numbered_lines() {
        let p = prompt("раніше", "астрономія, Хаббл", "uk", &["а".into(), "б".into()]);
        assert!(p.contains("Ukrainian") && p.contains("астрономія, Хаббл") && p.contains("раніше"));
        assert!(p.contains("1. а\n2. б\n"));
    }
}
