//! Транскрибування аудіо й відео: файл або URL → компактний Opus → Gemini Transcribe 1 →
//! текст з мітками часу й мовцями → (за бажання) розумна вичитка і підсумки.

use crate::genai::{self, Client, TPart, TranscribeCfg};
use crate::media::{self, MediaInfo};
use crate::refine;
use crate::report;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub speaker: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Transcript {
    pub title: String,
    pub source: String,
    pub language: String,
    pub duration_s: f64,
    /// Чи є точні мітки часу (з wordTimestamp); інакше час відомий лише з точністю до частини.
    pub timed: bool,
    pub segments: Vec<Segment>,
}

fn ends_sentence(w: &str) -> bool {
    let w = w.trim_end_matches(['"', '»', ')', '\'']);
    w.ends_with('.') || w.ends_with('?') || w.ends_with('!') || w.ends_with('…')
}

/// Будує сегменти з відповіді: межі за кінцем речення (якщо сегмент ≥ 4 с), паузою > 1.2 с,
/// довжиною > 25 с і зміною мовця. Без міток часу кожна частина відповіді стає одним сегментом.
pub fn build_segments(parts: &[TPart], offset: f64, part_len: f64) -> (Vec<Segment>, bool) {
    let mut out = vec![];
    let timed = parts.iter().any(|p| !p.words.is_empty());
    if !timed {
        let n = parts.len().max(1) as f64;
        for (i, p) in parts.iter().enumerate() {
            let t = p.text.trim();
            if !t.is_empty() {
                out.push(Segment { start: offset + part_len * i as f64 / n, end: offset + part_len * (i + 1) as f64 / n,
                                   speaker: p.speaker.clone(), text: t.to_string() });
            }
        }
        return (out, false);
    }
    for p in parts {
        let mut cur: Option<Segment> = None;
        let mut last_end = 0.0;
        for w in &p.words {
            let word = w.word.trim();
            if word.is_empty() {
                continue;
            }
            let (ws, we) = (offset + w.start, offset + w.end.max(w.start));
            if let Some(c) = &cur {
                if ws - last_end > 1.2 || ws - c.start > 25.0 {
                    out.push(cur.take().unwrap());
                }
            }
            let c = cur.get_or_insert_with(|| Segment { start: ws, end: we, speaker: p.speaker.clone(), text: String::new() });
            if !c.text.is_empty() {
                c.text.push(' ');
            }
            c.text.push_str(word);
            c.end = we;
            last_end = we;
            if ends_sentence(word) && c.end - c.start >= 4.0 {
                out.push(cur.take().unwrap());
            }
        }
        if let Some(c) = cur {
            out.push(c);
        }
    }
    (out, true)
}

pub fn hms(t: f64) -> String {
    let s = t.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

fn srt_time(t: f64) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// «spk_1» → «Мовець 1»
pub fn speaker_name(label: &str) -> String {
    let n = label.trim().trim_start_matches("spk").trim_start_matches(['_', ':', ' ']);
    if label.is_empty() { String::new() } else if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() {
        crate::i18n::tf("trn.speaker", &[&n])
    } else { label.to_string() }
}

impl Transcript {
    pub fn to_txt(&self) -> String {
        let mut s = String::new();
        let mut prev_spk = String::new();
        for seg in &self.segments {
            let spk = speaker_name(&seg.speaker);
            let head = if !spk.is_empty() && spk != prev_spk { format!("{spk}: ") } else { String::new() };
            prev_spk = spk;
            let _ = writeln!(s, "[{}] {head}{}", hms(seg.start), seg.text);
        }
        s
    }

    pub fn to_md(&self) -> String {
        let mut s = format!("# {}\n\n", self.title);
        if !self.source.is_empty() {
            let _ = writeln!(s, "{}: {}  ", crate::i18n::t("trn.source"), self.source);
        }
        let _ = writeln!(s, "{}: {}\n", crate::i18n::t("trn.duration"), hms(self.duration_s));
        let mut prev_spk = String::new();
        for seg in &self.segments {
            let spk = speaker_name(&seg.speaker);
            if !spk.is_empty() && spk != prev_spk {
                let _ = writeln!(s, "**{spk}** `{}`  \n{}\n", hms(seg.start), seg.text);
            } else {
                let _ = writeln!(s, "`{}` {}\n", hms(seg.start), seg.text);
            }
            prev_spk = spk;
        }
        s
    }

    pub fn to_srt(&self) -> String {
        let mut s = String::new();
        for (i, seg) in self.segments.iter().enumerate() {
            let spk = speaker_name(&seg.speaker);
            let text = if spk.is_empty() { seg.text.clone() } else { format!("{spk}: {}", seg.text) };
            let _ = writeln!(s, "{}\n{} --> {}\n{}\n", i + 1, srt_time(seg.start), srt_time(seg.end.max(seg.start + 0.5)), text);
        }
        s
    }

    /// Нумерований вигляд для моделі: «[12] 03:41 Мовець 1: текст».
    pub fn numbered(&self) -> String {
        let mut s = String::new();
        for (i, seg) in self.segments.iter().enumerate() {
            let spk = speaker_name(&seg.speaker);
            let spk = if spk.is_empty() { String::new() } else { format!(" {spk}:") };
            let _ = writeln!(s, "[{i}] {}{spk} {}", hms(seg.start), seg.text);
        }
        s
    }

    pub fn plain_text(&self) -> String {
        self.segments.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    /// Записує transcript{suffix}.txt/.md/.srt/.json у теку.
    pub fn save(&self, dir: &Path, suffix: &str) -> Vec<PathBuf> {
        let mut out = vec![];
        let base = dir.join(format!("transcript{suffix}"));
        let mut items: Vec<(&str, String)> = vec![("txt", self.to_txt()), ("md", self.to_md())];
        if self.timed {
            items.push(("srt", self.to_srt()));
        }
        items.push(("json", serde_json::to_string_pretty(self).unwrap_or_default()));
        for (ext, body) in items {
            let p = base.with_extension(ext);
            if std::fs::write(&p, body).is_ok() {
                out.push(p);
            }
        }
        out
    }
}

// ------------------------------------------------------------------ завдання

#[derive(Clone, Debug)]
pub enum Source {
    File(PathBuf),
    Url(String),
    /// Готовий текст (наприклад, діалог синхронного перекладу) лише для вичитки й підсумків.
    Text { title: String, transcript: Transcript },
}

#[derive(Clone, Debug)]
pub struct JobSpec {
    pub source: Source,
    pub out_root: PathBuf,
    pub language_codes: Vec<String>,
    pub diarization: bool,
    pub timestamps: bool,
    pub smart: bool,
    pub vocabulary: Vec<String>,
    pub context: String,
    pub proofread: bool,
    pub search: bool,
    pub summary_short: bool,
    pub summary_detailed: bool,
    pub summary_lang: String,
    pub text_model: String,
    pub thinking: String,
    pub pdf_engine: String,
    pub keep_audio: bool,
    /// Переклад транскрипту (субтитри й текст) і озвучка.
    pub translate: bool,
    pub dub: bool,
    pub target_lang: String,
    pub review: bool,
    pub dub_opts: crate::dub::DubOpts,
    pub bg_volume: f32,
    pub keep_original_track: bool,
    /// під озвучку класти фон без голосу (HT-Demucs) замість приглушеного оригіналу
    pub bg_separate: bool,
    pub profile: ProfileRef,
    /// «gemini» (хмарне розпізнавання) або «whisper» (локальна модель)
    pub engine: String,
    pub whisper_model: String,
    /// запис наради: лівий канал співрозмовники, правий я (мовців розділяють канали)
    pub meeting: bool,
    /// тека результатів замість Transcripts/<дата_назва> (наприклад, тека наради)
    pub folder: Option<PathBuf>,
}

impl Default for JobSpec {
    fn default() -> Self {
        Self {
            source: Source::Url(String::new()), out_root: PathBuf::new(), language_codes: vec![], diarization: false,
            timestamps: true, smart: false, vocabulary: vec![], context: String::new(), proofread: false, search: false,
            summary_short: false, summary_detailed: false, summary_lang: "uk".into(), text_model: String::new(),
            thinking: String::new(), pdf_engine: String::new(), keep_audio: true, translate: false, dub: false,
            target_lang: "uk".into(), review: false, dub_opts: Default::default(), bg_volume: 0.2, keep_original_track: true,
            bg_separate: false, profile: ProfileRef::default(), engine: "gemini".into(),
            whisper_model: crate::whisper::DEFAULT_MODEL.into(), meeting: false, folder: None,
        }
    }
}

/// Дані профілю перекладу для інструкцій і глосарія (напрямок стає відомим лише після розпізнавання).
#[derive(Clone, Debug, Default)]
pub struct ProfileRef {
    pub left: String,
    pub right: String,
    pub instr_fwd: String,
    pub instr_rev: String,
    pub glossary_text: String,
    pub glossary_file: String,
}

impl ProfileRef {
    pub fn instruction(&self, src: &str, tgt: &str) -> String {
        let text = if src == self.left && tgt == self.right { self.instr_fwd.as_str() }
                   else if src == self.right && tgt == self.left { self.instr_rev.as_str() } else { "" };
        crate::config::build_instruction(&crate::config::InstructionInput {
            src, tgt, glossary_left: &self.left, text, glossary: &self.glossary_text, file: &self.glossary_file,
        }).0
    }
}

/// Мова тексту: з відповіді моделі, з підказки або за часткою кирилиці.
pub fn detect_lang(tr: &Transcript, hints: &[String]) -> String {
    let l = tr.language.split(['-', '_']).next().unwrap_or("").to_lowercase();
    if !l.is_empty() {
        return l;
    }
    if hints.len() == 1 {
        return hints[0].split('-').next().unwrap_or("").to_lowercase();
    }
    let txt = tr.plain_text();
    let letters = txt.chars().filter(|c| c.is_alphabetic()).count().max(1);
    let cyr = txt.chars().filter(|c| ('\u{0400}'..='\u{04FF}').contains(c)).count();
    if cyr * 2 > letters { "uk".into() } else { "en".into() }
}

#[derive(Clone, Debug, Default)]
pub struct JobState {
    pub running: bool,
    pub stage: String,
    pub progress: f32,
    pub log: Vec<String>,
    pub files: Vec<PathBuf>,
    pub folder: Option<PathBuf>,
    pub error: Option<String>,
    pub preview: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

pub struct Job {
    pub state: Arc<Mutex<JobState>>,
    pub cancel: Arc<AtomicBool>,
}

impl Default for Job {
    fn default() -> Self {
        Self { state: Arc::new(Mutex::new(JobState::default())), cancel: Arc::new(AtomicBool::new(false)) }
    }
}

struct Ctx<'a> {
    st: &'a Mutex<JobState>,
    cancel: &'a AtomicBool,
}

impl Ctx<'_> {
    fn stage(&self, s: String, p: f32) {
        log::info!("transcribe: {s}");
        let mut g = self.st.lock().unwrap();
        g.log.push(format!("{} {s}", chrono::Local::now().format("%H:%M:%S")));
        g.stage = s;
        g.progress = p;
    }
    fn progress(&self, p: f32) {
        self.st.lock().unwrap().progress = p;
    }
    fn note(&self, s: String) {
        log::info!("transcribe: {s}");
        self.st.lock().unwrap().log.push(format!("{} {s}", chrono::Local::now().format("%H:%M:%S")));
    }
    fn files(&self, f: Vec<PathBuf>) {
        let mut g = self.st.lock().unwrap();
        for p in f {
            if !g.files.contains(&p) {
                g.files.push(p);
            }
        }
    }
    fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) { Err(crate::i18n::t("trn.cancelled").into()) } else { Ok(()) }
    }
    fn tokens(&self, i: u64, o: u64) {
        let mut g = self.st.lock().unwrap();
        g.tokens_in += i;
        g.tokens_out += o;
    }
}

/// Розпізнавання локальною моделлю Whisper. Для запису наради канали розпізнаються окремо:
/// лівий (співрозмовники) і правий (я), тож мовців розділено без діаризації.
fn transcribe_local(spec: &JobSpec, ctx: &Ctx, input: &Path, title: &str, info: &MediaInfo, total: f64) -> Result<Transcript, String> {
    use crate::i18n::{t, tf};
    let model = crate::whisper::model_path(&spec.whisper_model);
    if !model.is_file() {
        return Err(tf("whisper.no_model", &[&spec.whisper_model]));
    }
    let lang: Option<String> = match spec.language_codes.as_slice() {
        [one] => one.split('-').next().map(|s| s.to_string()),
        _ => None,
    };
    let prompt = spec.vocabulary.iter().take(60).cloned().collect::<Vec<_>>().join(", ");
    if spec.diarization && !spec.meeting {
        ctx.note(t("whisper.no_diarization").into());
    }
    let stereo = spec.meeting && media::channels(input).unwrap_or(1) >= 2;
    let passes: Vec<(Option<u32>, String)> = if stereo {
        vec![(Some(0), t("meet.others").to_string()), (Some(1), t("meet.me").to_string())]
    } else {
        vec![(None, String::new())]
    };
    let n = passes.len();
    let mut results = Vec::new();
    let mut language = String::new();
    for (i, (ch, label)) in passes.iter().enumerate() {
        ctx.check()?;
        let base = 0.15 + 0.55 * i as f32 / n as f32;
        ctx.stage(tf("whisper.st_decode", &[&hms(total)]), base);
        let pcm = media::to_pcm16k(input, *ch, ctx.cancel)?;
        ctx.check()?;
        let who = if label.is_empty() { String::new() } else { format!(" · {label}") };
        ctx.stage(format!("{}{who}", tf("whisper.st_run", &[&spec.whisper_model])), base);
        let prog = |p: f32| ctx.progress(base + 0.55 / n as f32 * p.clamp(0.0, 1.0));
        let (segs, code) = crate::whisper::transcribe(&model, &pcm, lang.as_deref(), &prompt, &prog, ctx.cancel)?;
        if language.is_empty() { language = code; }
        results.push((label.clone(), segs));
    }
    let segments = if stereo {
        let me = results.pop().map(|r| r.1).unwrap_or_default();
        let others = results.pop().map(|r| r.1).unwrap_or_default();
        crate::whisper::merge_channels(others, me, &t("meet.others"), &t("meet.me"))
    } else {
        results.pop().map(|r| r.1).unwrap_or_default()
    };
    ctx.note(tf("whisper.done", &[&segments.len(), &spec.whisper_model]));
    Ok(Transcript {
        title: title.to_string(),
        source: if info.url.is_empty() { title.to_string() } else { info.url.clone() },
        language, duration_s: total, timed: true, segments,
    })
}

fn slug(s: &str) -> String {
    let mut o: String = s.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    while o.contains("__") {
        o = o.replace("__", "_");
    }
    o.trim_matches('_').chars().take(60).collect()
}

impl Job {
    pub fn start(&self, spec: JobSpec, key: String) {
        {
            let mut g = self.state.lock().unwrap();
            *g = JobState { running: true, ..Default::default() };
        }
        self.cancel.store(false, Ordering::Relaxed);
        let (st, cancel) = (self.state.clone(), self.cancel.clone());
        std::thread::Builder::new().name("transcribe".into()).spawn(move || {
            let ctx = Ctx { st: &st, cancel: &cancel };
            let r = run(&spec, &key, &ctx);
            let mut g = st.lock().unwrap();
            g.running = false;
            match r {
                Ok(()) => {
                    g.stage = crate::i18n::t("trn.done").into();
                    g.progress = 1.0;
                }
                Err(e) => {
                    log::error!("transcribe: {e}");
                    g.error = Some(e);
                }
            }
        }).ok();
    }
}

fn run(spec: &JobSpec, key: &str, ctx: &Ctx) -> Result<(), String> {
    use crate::i18n::{t, tf};
    let local = spec.engine == "whisper" && !matches!(spec.source, Source::Text { .. });
    let mut spec_ai = spec.clone();
    if key.trim().is_empty() {
        if !local {
            return Err(t("trn.no_key").into());
        }
        // локальне розпізнавання працює без ключа; вичитка, переклад і підсумки потребують Gemini
        if spec.proofread || spec.translate || spec.dub || spec.summary_short || spec.summary_detailed {
            ctx.note(t("whisper.no_key_ai").into());
        }
        spec_ai.proofread = false;
        spec_ai.translate = false;
        spec_ai.dub = false;
        spec_ai.summary_short = false;
        spec_ai.summary_detailed = false;
    }
    let spec = &spec_ai;
    let client = Client::new(key);
    // назва й тека
    let title = match &spec.source {
        Source::File(p) => p.file_stem().and_then(|s| s.to_str()).unwrap_or("audio").to_string(),
        Source::Url(u) => u.clone(),
        Source::Text { title, .. } => title.clone(),
    };
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M");
    let folder = spec.folder.clone().unwrap_or_else(|| spec.out_root.join("Transcripts").join(format!("{stamp}_{}", slug(&title))));
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    ctx.st.lock().unwrap().folder = Some(folder.clone());
    let tmp = folder.join("_work");

    let mut media_input: Option<PathBuf> = None;
    let mut transcript = if let Source::Text { transcript, .. } = &spec.source {
        transcript.clone()
    } else {
        // 1. джерело
        let (input, info) = match &spec.source {
            Source::Url(u) => {
                ctx.stage(t("trn.st_download").into(), 0.0);
                let (p, mi) = media::download(u, &tmp, spec.dub, ctx.cancel, &|p, s| {
                    ctx.progress(p * 0.15);
                    if !s.is_empty() { ctx.st.lock().unwrap().stage = format!("{} {s}", t("trn.st_download")); }
                })?;
                ctx.note(tf("trn.downloaded", &[&mi.title, &(std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) / 1_048_576)]));
                (p, mi)
            }
            Source::File(p) => (p.clone(), MediaInfo { title: title.clone(), ..Default::default() }),
            Source::Text { .. } => unreachable!(),
        };
        ctx.check()?;
        let title = if info.title.is_empty() { title.clone() } else { info.title.clone() };
        let total = media::duration(&input).unwrap_or(info.duration_s);
        if local {
            let tr = transcribe_local(spec, ctx, &input, &title, &info, total)?;
            media_input = Some(input.clone());
            ctx.files(tr.save(&folder, ""));
            tr
        } else {
        // 2. конвертування й нарізка: з розподілом на мовців по 15 хв (обмеження моделі), інакше по 30 хв
        let seg_s: u32 = if spec.diarization { 900 } else { 1800 };
        ctx.stage(tf("trn.st_convert", &[&hms(total)]), 0.15);
        let parts = media::to_speech(&input, &tmp.join("parts"), if total > seg_s as f64 + 30.0 { seg_s } else { 0 }, total,
                                     ctx.cancel, &|p, _| ctx.progress(0.15 + p * 0.1))?;
        let size: u64 = parts.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
        ctx.note(tf("trn.converted", &[&parts.len(), &format!("{:.1}", size as f64 / 1_048_576.0)]));
        if matches!(spec.source, Source::Url(_)) && !spec.keep_audio && !spec.dub {
            let _ = std::fs::remove_file(&input);
        }
        media_input = Some(input.clone());
        ctx.check()?;
        // 3. розпізнавання частин
        let cfg = TranscribeCfg {
            mode: if spec.smart && !spec.diarization && !spec.timestamps { "SMART".into() } else { "VERBATIM".into() },
            word_timestamps: spec.timestamps,
            diarization: spec.diarization,
            language_codes: spec.language_codes.clone(),
            vocabulary: spec.vocabulary.clone(),
        };
        let mut tr = Transcript { title: title.clone(), source: if info.url.is_empty() { title.clone() } else { info.url.clone() },
                                  duration_s: total, timed: cfg.word_timestamps, ..Default::default() };
        let mut offset = 0.0;
        let n = parts.len();
        for (i, part) in parts.iter().enumerate() {
            ctx.check()?;
            let plen = media::duration(part).unwrap_or(seg_s as f64);
            ctx.stage(tf("trn.st_transcribe", &[&(i + 1), &n]), 0.25 + 0.45 * i as f32 / n as f32);
            let file = client.upload(part, media::SPEECH_MIME).map_err(|e| e.to_string())?;
            let res = client.transcribe(genai::TRANSCRIBE_MODEL, &file, &cfg);
            client.delete(&file);
            let (tparts, vocab_ok) = res.map_err(|e| e.to_string())?;
            if !vocab_ok && i == 0 {
                ctx.note(t("trn.vocab_dropped").into());
            }
            if tr.language.is_empty() {
                tr.language = tparts.iter().map(|p| p.language.clone()).find(|l| !l.is_empty()).unwrap_or_default();
            }
            let (segs, timed) = build_segments(&tparts, offset, plen);
            tr.timed &= timed;
            tr.segments.extend(segs);
            offset += plen;
            // проміжний результат, щоб довгі записи не втрачались
            ctx.files(tr.save(&folder, ""));
            ctx.st.lock().unwrap().preview = tr.to_txt().chars().take(20_000).collect();
        }
        if !spec.keep_audio {
            let _ = std::fs::remove_dir_all(tmp.join("parts"));
        }
        if !info.description.is_empty() || !info.uploader.is_empty() {
            let meta = format!("{}\n{}\n{}\n\n{}", tr.title, info.uploader, info.url, info.description);
            let _ = std::fs::write(folder.join("source_info.txt"), meta);
        }
        // контекст з метаданих для вичитки
        tr
        }
    };
    if transcript.title.is_empty() {
        transcript.title = title.clone();
    }
    ctx.files(transcript.save(&folder, ""));
    ctx.st.lock().unwrap().preview = transcript.to_txt().chars().take(20_000).collect();
    if transcript.segments.is_empty() {
        return Err(t("trn.empty").into());
    }

    // 4. розумна вичитка
    let mut context = spec.context.clone();
    if let Ok(meta) = std::fs::read_to_string(folder.join("source_info.txt")) {
        context = format!("{context}\n\nSource metadata:\n{meta}");
    }
    let text_for_summary = if spec.proofread {
        ctx.check()?;
        ctx.stage(t("trn.st_context").into(), 0.72);
        let opts = refine::Opts { model: spec.text_model.clone(), thinking: spec.thinking.clone(), search: spec.search };
        let (corrected, report_md, used) = refine::proofread(&client, &opts, &transcript, &context, &spec.vocabulary, &|i, n| {
            ctx.stage(tf("trn.st_proof", &[&i, &n]), 0.75 + 0.1 * i as f32 / n.max(1) as f32);
        }, ctx.cancel).map_err(|e| e.to_string())?;
        ctx.tokens(used.0, used.1);
        let mut f = corrected.save(&folder, "_corrected");
        let p = folder.join("corrections.md");
        if std::fs::write(&p, &report_md).is_ok() { f.push(p); }
        ctx.files(f);
        ctx.st.lock().unwrap().preview = corrected.to_txt().chars().take(20_000).collect();
        corrected
    } else {
        transcript
    };

    // 5. переклад і озвучка
    if spec.translate || spec.dub {
        ctx.check()?;
        let src = detect_lang(&text_for_summary, &spec.language_codes);
        let tgt = spec.target_lang.clone();
        if src == tgt {
            ctx.note(tf("trn.same_lang", &[&src.to_uppercase()]));
        } else {
            let opts = refine::Opts { model: spec.text_model.clone(), thinking: spec.thinking.clone(), search: false };
            let instruction = spec.profile.instruction(&src, &tgt);
            ctx.stage(tf("trn.st_translate", &[&src.to_uppercase(), &tgt.to_uppercase()]), 0.86);
            let (translated, used) = crate::dub::translate(&client, &opts, &text_for_summary, &src, &tgt, &instruction, &context, spec.dub,
                spec.review, &|i, n| ctx.stage(tf("trn.st_translate_n", &[&src.to_uppercase(), &tgt.to_uppercase(), &i, &n]), 0.86 + 0.04 * i as f32 / n.max(1) as f32),
                ctx.cancel).map_err(|e| e.to_string())?;
            ctx.tokens(used.0, used.1);
            ctx.files(translated.save(&folder, &format!("_{tgt}")));
            if spec.dub {
                if !translated.timed {
                    ctx.note(t("trn.dub_needs_time").into());
                } else if let Some(orig) = media_input.as_ref().filter(|p| p.is_file()) {
                    ctx.stage(t("trn.st_tts").into(), 0.9);
                    let wav = tmp.join(format!("dub_{tgt}.wav"));
                    let n = translated.segments.len();
                    crate::dub::synthesize(&client, &spec.dub_opts, &translated, &wav, &tmp.join("tts"),
                        &|i, _| ctx.stage(tf("trn.st_tts_n", &[&i, &n]), 0.9 + 0.07 * i as f32 / n.max(1) as f32), ctx.cancel)?;
                    ctx.check()?;
                    let background = if spec.bg_separate {
                        ctx.stage(t("trn.st_stems").into(), 0.97);
                        match crate::stems::background(orig, &tmp, &|p| ctx.stage(tf("trn.st_stems_p", &[&format!("{:.0}", p * 100.0)]), 0.97), ctx.cancel) {
                            Ok(b) => Some(b),
                            Err(e) => {
                                ctx.check()?;
                                ctx.note(tf("trn.stems_failed", &[&e]));
                                None
                            }
                        }
                    } else { None };
                    ctx.stage(t("trn.st_mux").into(), 0.98);
                    let video = crate::dub::has_video(orig);
                    let srt = folder.join(format!("transcript_{tgt}.srt"));
                    let base = folder.join(format!("{}_{tgt}", slug(&text_for_summary.title)));
                    let out = crate::dub::mux(orig, &wav, srt.is_file().then_some(srt.as_path()), &base, spec.bg_volume,
                                              spec.keep_original_track, video, &src, &tgt, background.as_deref())?;
                    ctx.note(tf("trn.dub_done", &[&out.file_name().unwrap_or_default().to_string_lossy()]));
                    ctx.files(vec![out]);
                } else {
                    ctx.note(t("trn.dub_no_media").into());
                }
            }
        }
    }
    if !spec.keep_audio {
        let _ = std::fs::remove_dir_all(&tmp);
    }

    // 6. підсумки
    for (enabled, kind, name) in [(spec.summary_short, refine::SummaryKind::Short, "summary_short"),
                                  (spec.summary_detailed, refine::SummaryKind::Detailed, "summary_detailed")] {
        if !enabled {
            continue;
        }
        ctx.check()?;
        ctx.stage(t(if kind == refine::SummaryKind::Short { "trn.st_short" } else { "trn.st_detailed" }).into(), 0.88);
        let opts = refine::Opts { model: spec.text_model.clone(), thinking: spec.thinking.clone(), search: false };
        let (md, used) = refine::summarize(&client, &opts, &text_for_summary, &context, kind, &spec.summary_lang).map_err(|e| e.to_string())?;
        ctx.tokens(used.0, used.1);
        let (files, warn) = report::save_document(&md, &folder.join(name), &text_for_summary.title, &spec.summary_lang, &spec.pdf_engine);
        if let Some(w) = warn { ctx.note(w); }
        ctx.files(files);
    }
    let (ti, to) = { let g = ctx.st.lock().unwrap(); (g.tokens_in, g.tokens_out) };
    if ti + to > 0 {
        ctx.note(tf("trn.tokens", &[&ti, &to]));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::genai::Word;

    fn w(word: &str, s: f64, e: f64) -> Word { Word { word: word.into(), start: s, end: e } }

    #[test]
    fn segments_from_words() {
        let parts = vec![
            TPart { speaker: "spk_1".into(), words: vec![w("Good", 0.0, 0.3), w("morning", 0.3, 0.8), w("everyone.", 0.8, 4.2),
                    w("Let's", 4.3, 4.6), w("start.", 4.6, 5.0), w("Now", 7.0, 7.2), w("ACME.", 7.2, 7.8)], ..Default::default() },
            TPart { speaker: "spk_2".into(), words: vec![w("Дякую.", 8.0, 8.5)], ..Default::default() },
        ];
        let (s, timed) = build_segments(&parts, 600.0, 900.0);
        assert!(timed);
        assert_eq!(s.len(), 4, "{s:?}");
        assert_eq!(s[0].text, "Good morning everyone.");
        assert_eq!(s[0].start, 600.0);
        assert_eq!(s[1].text, "Let's start.");
        assert_eq!(s[2].text, "Now ACME.");
        assert_eq!(s[3].speaker, "spk_2");
    }

    #[test]
    fn untimed_parts_and_outputs() {
        let parts = vec![TPart { text: "One.".into(), ..Default::default() }, TPart { text: "Two.".into(), ..Default::default() }];
        let (s, timed) = build_segments(&parts, 1800.0, 600.0);
        assert!(!timed);
        assert_eq!((s[1].start, s[1].end), (2100.0, 2400.0));
        let tr = Transcript { title: "T".into(), segments: vec![Segment { start: 3725.0, end: 3727.0, speaker: "spk_1".into(), text: "Hi".into() }],
                              timed: true, ..Default::default() };
        assert!(tr.to_txt().starts_with("[1:02:05] "));
        assert!(tr.to_srt().contains("01:02:05,000 --> 01:02:07,000"));
        assert!(tr.numbered().starts_with("[0] 1:02:05 "));
        assert_eq!(slug("Нарада: ACME / 10.12"), "Нарада_ACME_10_12");
    }
}
