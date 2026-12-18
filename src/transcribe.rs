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
    /// глосарій термінів із транскрипту перед перекладом (Gemini)
    pub auto_glossary: bool,
    pub gloss_model: String,
    pub gloss_search: bool,
    /// пауза після глосарія для перевірки й виправлення
    pub gloss_pause: bool,
    /// переклад: «gemini» або «local»
    pub translate_engine: String,
    pub local_llm_url: String,
    pub local_llm_model: String,
    /// якщо оцінка вартості перекладу перевищує межу (USD), завдання чекає на підтвердження; 0 = не питати
    pub cost_limit: f64,
    /// оцінка вартості хвилини (USD) для перевірки межі
    pub cost_per_min: f64,
    /// без участі людини: замість паузи глосарій перевіряє модель, а перевищення межі витрат зупиняє завдання
    pub auto_mode: bool,
    /// моделі етапів; порожньо = text_model (або типова модель розпізнавання)
    pub asr_model: String,
    pub proof_model: String,
    pub translate_model: String,
    pub voice_model: String,
    /// примітки для журналу (наприклад, заміна виведеної моделі)
    pub notes: Vec<String>,
    /// продовжити незавершене завдання з тим самим джерелом у його теці
    pub resume: bool,
    /// перезапуск з етапу: усе з цього етапу й далі робиться наново (id етапу з `vtx::plan`)
    pub redo_from: String,
    /// тека попереднього запуску, у якій перезапускати (також завершене завдання)
    pub restart_dir: Option<PathBuf>,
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
            auto_glossary: false, gloss_model: "gemini-4-hydrogen".into(), gloss_search: false, gloss_pause: false,
            translate_engine: "gemini".into(), local_llm_url: String::new(), local_llm_model: String::new(),
            cost_limit: 0.0, cost_per_min: 0.0, auto_mode: false,
            asr_model: String::new(), proof_model: String::new(), translate_model: String::new(), voice_model: String::new(), notes: vec![],
            resume: false,
            redo_from: String::new(),
            restart_dir: None,
        }
    }
}

impl JobSpec {
    fn pick<'a>(&'a self, m: &'a str) -> &'a str {
        if m.trim().is_empty() { &self.text_model } else { m }
    }
    pub fn asr(&self) -> &str {
        if self.asr_model.trim().is_empty() { genai::TRANSCRIBE_MODEL } else { &self.asr_model }
    }
    pub fn proof(&self) -> &str {
        self.pick(&self.proof_model)
    }
    pub fn translator(&self) -> &str {
        self.pick(&self.translate_model)
    }
    pub fn voicer(&self) -> &str {
        self.pick(&self.voice_model)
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
    /// етапи воркфлоу з їхнім станом
    pub steps: Vec<crate::vtx::Step>,
    /// на що чекає завдання: «review» (перевірка глосарія) або «cost» (підтвердження витрат)
    pub waiting: Option<String>,
    /// файл, який варто відкрити під час очікування (глосарій)
    pub waiting_file: Option<PathBuf>,
    /// орієнтовна вартість завдання, USD
    pub cost_estimate: f64,
    /// етап, що виконується зараз: туди йдуть записи журналу
    pub current_step: String,
}

impl JobState {
    /// Запис у журнал завдання й у журнал поточного етапу.
    fn push_log(&mut self, line: String) {
        let cur = self.current_step.clone();
        if let Some(s) = self.steps.iter_mut().find(|s| s.id == cur) {
            s.log.push(line.clone());
        }
        self.log.push(line);
    }
}

pub struct Job {
    pub state: Arc<Mutex<JobState>>,
    pub cancel: Arc<AtomicBool>,
    /// продовжити після паузи
    pub resume: Arc<AtomicBool>,
}

impl Default for Job {
    fn default() -> Self {
        Self { state: Arc::new(Mutex::new(JobState::default())), cancel: Arc::new(AtomicBool::new(false)), resume: Arc::new(AtomicBool::new(false)) }
    }
}

struct Ctx<'a> {
    st: &'a Mutex<JobState>,
    cancel: &'a Arc<AtomicBool>,
    resume: &'a AtomicBool,
}

impl Ctx<'_> {
    /// Стан етапу воркфлоу.
    fn step(&self, id: &str, state: crate::vtx::StepState) {
        use crate::vtx::StepState;
        let mut g = self.st.lock().unwrap();
        let now = chrono::Local::now().format("%H:%M:%S");
        if let Some(s) = g.steps.iter_mut().find(|s| s.id == id) {
            if s.state != state {
                let what = match state {
                    StepState::Running => "▶ почато",
                    StepState::Done => "✓ готово",
                    StepState::Failed => "✗ помилка",
                    StepState::Waiting => "⏸ чекає на вас",
                    StepState::Skipped => "– пропущено",
                    StepState::Pending => "",
                };
                if !what.is_empty() { s.log.push(format!("{now} {what}")); }
            }
            s.state = state;
            if state == StepState::Done {
                s.progress = 1.0;
            }
        }
        if state == StepState::Running {
            g.current_step = id.to_string();
        }
    }
    fn step_progress(&self, id: &str, p: f32) {
        if let Some(s) = self.st.lock().unwrap().steps.iter_mut().find(|s| s.id == id) {
            s.progress = p.clamp(0.0, 1.0);
        }
    }
    fn step_note(&self, id: &str, note: String) {
        if let Some(s) = self.st.lock().unwrap().steps.iter_mut().find(|s| s.id == id) {
            // щосекундний хід («частин 3 з 24 · 2:15») у журнал не пишемо
            if s.state != crate::vtx::StepState::Running || s.note.is_empty() {
                s.log.push(format!("{} {note}", chrono::Local::now().format("%H:%M:%S")));
            }
            s.note = note;
        }
    }
    /// Пауза до натискання «Продовжити» або скасування.
    fn wait(&self, id: &str, file: Option<PathBuf>) -> Result<(), String> {
        self.resume.store(false, Ordering::Relaxed);
        self.step(id, crate::vtx::StepState::Waiting);
        {
            let mut g = self.st.lock().unwrap();
            g.waiting = Some(id.to_string());
            g.waiting_file = file;
        }
        while !self.resume.swap(false, Ordering::Relaxed) {
            if self.cancel.load(Ordering::Relaxed) {
                self.st.lock().unwrap().waiting = None;
                return Err(crate::i18n::t("trn.cancelled").into());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        {
            let mut g = self.st.lock().unwrap();
            g.waiting = None;
            g.waiting_file = None;
        }
        self.step(id, crate::vtx::StepState::Done);
        Ok(())
    }
    fn stage(&self, s: String, p: f32) {
        log::info!("transcribe: {s}");
        let mut g = self.st.lock().unwrap();
        g.push_log(format!("{} {s}", chrono::Local::now().format("%H:%M:%S")));
        g.stage = s;
        g.progress = p;
    }
    fn progress(&self, p: f32) {
        self.st.lock().unwrap().progress = p;
    }
    /// Оновити рядок стану без запису в журнал (для щосекундного ходу етапу).
    fn stage_quiet(&self, s: String, p: f32) {
        let mut g = self.st.lock().unwrap();
        g.stage = s;
        g.progress = p;
    }
    fn note(&self, s: String) {
        log::info!("transcribe: {s}");
        self.st.lock().unwrap().push_log(format!("{} {s}", chrono::Local::now().format("%H:%M:%S")));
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
        let prog = |p: f32| {
            ctx.progress(base + 0.55 / n as f32 * p.clamp(0.0, 1.0));
            ctx.step_progress("asr", (i as f32 + p.clamp(0.0, 1.0)) / n as f32);
        };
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
            *g = JobState { running: true, steps: crate::vtx::plan(&spec), ..Default::default() };
        }
        self.cancel.store(false, Ordering::Relaxed);
        self.resume.store(false, Ordering::Relaxed);
        let (st, cancel, resume) = (self.state.clone(), self.cancel.clone(), self.resume.clone());
        let resumable = spec.resume && spec.folder.is_none() && source_key(&spec.source).is_some();
        std::thread::Builder::new().name("transcribe".into()).spawn(move || {
            let ctx = Ctx { st: &st, cancel: &cancel, resume: &resume };
            let r = run(&spec, &key, &ctx);
            let mut g = st.lock().unwrap();
            g.running = false;
            g.waiting = None;
            use crate::vtx::StepState;
            let failed = r.is_err();
            for s in g.steps.iter_mut() {
                s.state = match s.state {
                    StepState::Running | StepState::Waiting if failed => StepState::Failed,
                    StepState::Running | StepState::Waiting => StepState::Done,
                    StepState::Pending => StepState::Skipped,
                    other => other,
                };
            }
            match r {
                Ok(()) => {
                    g.stage = crate::i18n::t("trn.done").into();
                    g.progress = 1.0;
                }
                Err(e) => {
                    log::error!("transcribe: {e}");
                    g.push_log(format!("{} {e}", chrono::Local::now().format("%H:%M:%S")));
                    let cancelled = e == crate::i18n::t("trn.cancelled");
                    g.error = Some(if resumable && !cancelled && !e.contains(crate::i18n::t("wf.again")) {
                        format!("{e}\n{}", crate::i18n::t("wf.resume_hint"))
                    } else {
                        e
                    });
                }
            }
        }).ok();
    }
}

/// Стан завдання в його теці (`job.json`): дає змогу продовжити незавершене завдання з того самого
/// джерела, не завантажуючи, не розпізнаючи й не вичитуючи вдруге.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct JobMark {
    pub source: String,
    #[serde(default)]
    pub media: Option<PathBuf>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub uploader: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub duration_s: f64,
    /// підпис налаштувань розпізнавання, з якими зроблено transcript.json
    #[serde(default)]
    pub asr_sig: String,
    #[serde(default)]
    pub proof_sig: String,
    #[serde(default)]
    pub glossary: Option<PathBuf>,
    #[serde(default)]
    pub done: bool,
}

impl JobMark {
    fn path(folder: &Path) -> PathBuf {
        folder.join("job.json")
    }
    pub fn load(folder: &Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(Self::path(folder)).ok()?).ok()
    }
    fn save(&self, folder: &Path) {
        let _ = std::fs::write(Self::path(folder), serde_json::to_string_pretty(self).unwrap_or_default());
    }
}

/// Етапи у порядку виконання: перезапуск з етапу скидає його й усі наступні.
const STEP_ORDER: [&str; 12] = ["download", "asr", "glossary", "review", "cost", "proofread", "translate", "voices", "tts", "background", "mux", "summary"];

/// Скинути збережені результати етапу `from` і всіх наступних, щоб вони виконались наново.
fn invalidate_from(folder: &Path, mark: &mut JobMark, from: &str) {
    let Some(i) = STEP_ORDER.iter().position(|s| *s == from) else { return };
    let redo = |id: &str| STEP_ORDER.iter().position(|s| *s == id).is_some_and(|k| k >= i);
    let work = folder.join("_work");
    if redo("download") {
        if let Some(m) = mark.media.take() {
            if m.starts_with(folder) { let _ = std::fs::remove_file(m); }
        }
    }
    if redo("asr") { mark.asr_sig.clear(); }
    // «review» лишає глосарій з правками, лише проходить перевірку наново
    if redo("glossary") && from != "review" { mark.glossary = None; }
    if redo("proofread") { mark.proof_sig.clear(); }
    if redo("translate") { let _ = std::fs::remove_dir_all(work.join("translate")); }
    if redo("tts") { let _ = std::fs::remove_dir_all(work.join("tts")); }
    mark.done = false;
}

/// Ключ джерела для пошуку незавершеного завдання.
pub fn source_key(src: &Source) -> Option<String> {
    match src {
        Source::Url(u) => Some(u.trim().to_string()),
        Source::File(p) => Some(std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()).display().to_string()),
        Source::Text { .. } => None,
    }
}

/// Порівнюване джерело: для YouTube лише ідентифікатор відео (посилання бувають у різних формах).
pub fn norm_source(s: &str) -> String {
    let t = s.trim();
    let low = t.to_ascii_lowercase();
    if low.contains("youtu") {
        let id = t.split(['?', '&']).find_map(|p| p.strip_prefix("v=")).map(String::from).or_else(|| {
            ["youtu.be/", "/shorts/", "/live/", "/embed/"].iter().find_map(|m| t.split_once(m).map(|(_, r)| r.split(['?', '&', '/', '#']).next().unwrap_or("").to_string()))
        });
        if let Some(id) = id.filter(|i| i.len() >= 6) {
            return format!("yt:{id}");
        }
    }
    t.to_string()
}

/// Найновіша незавершена тека завдання з тим самим джерелом.
pub fn find_unfinished(out_root: &Path, key: &str) -> Option<(PathBuf, JobMark)> {
    let dir = out_root.join("Transcripts");
    let mut best: Option<(std::time::SystemTime, PathBuf, JobMark)> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let Some(m) = JobMark::load(&p).or_else(|| legacy_mark(&p, key)) else { continue };
        if m.done || norm_source(&m.source) != norm_source(key) {
            continue;
        }
        let t = std::fs::metadata(JobMark::path(&p)).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        if best.as_ref().is_none_or(|b| t > b.0) {
            best = Some((t, p, m));
        }
    }
    best.map(|(_, p, m)| (p, m))
}

/// Тека завдання попередніх версій (без job.json): джерело з source_info.txt, транскрипт є, готового відео немає.
/// Її результати вважаються зробленими з поточними налаштуваннями.
fn legacy_mark(dir: &Path, key: &str) -> Option<JobMark> {
    let info = std::fs::read_to_string(dir.join("source_info.txt")).ok()?;
    let lines: Vec<&str> = info.lines().collect();
    if lines.get(2).map(|l| norm_source(l)) != Some(norm_source(key)) || !dir.join("transcript.json").is_file() {
        return None;
    }
    let files: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    let has_video = files.iter().any(|f| {
        let n = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        n.len() > 7 && n.as_bytes()[n.len() - ext.len() - 4] == b'_' && matches!(ext.as_str(), "mp4" | "mkv" | "m4a")
    });
    if has_video {
        return None;
    }
    let media = std::fs::read_dir(dir.join("_work")).ok().map(|rd| {
        rd.flatten().map(|e| e.path()).filter(|p| {
            matches!(p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str(), "mkv" | "mp4" | "webm" | "m4a" | "opus" | "mp3")
        }).max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
    }).flatten();
    let glossary = files.iter().find(|f| {
        let n = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
        n.starts_with("glossary_") && n.ends_with(".txt") && !n.contains("_draft")
    }).cloned();
    Some(JobMark {
        source: key.to_string(), media, title: lines.first().unwrap_or(&"").to_string(), uploader: lines.get(1).unwrap_or(&"").to_string(),
        url: key.to_string(), description: lines.get(4..).map(|l| l.join("\n")).unwrap_or_default(), duration_s: 0.0,
        asr_sig: LEGACY.into(), proof_sig: LEGACY.into(), glossary, done: false,
    })
}

const LEGACY: &str = "legacy";

fn load_transcript(path: &Path) -> Option<Transcript> {
    serde_json::from_str::<Transcript>(&std::fs::read_to_string(path).ok()?).ok().filter(|t| !t.segments.is_empty())
}

fn run(spec: &JobSpec, key: &str, ctx: &Ctx) -> Result<(), String> {
    use crate::i18n::{t, tf};
    let local = spec.engine == "whisper" && !matches!(spec.source, Source::Text { .. });
    let mut spec_ai = spec.clone();
    if key.trim().is_empty() {
        if !local {
            return Err(t("trn.no_key").into());
        }
        // локальне розпізнавання працює без ключа; вичитка, глосарій і підсумки потребують Gemini,
        // переклад і озвучка теж, якщо вони не локальні
        let local_tr = spec.translate_engine == "local";
        let local_dub = local_tr && spec.dub_opts.engine == "local";
        if spec.proofread || spec.auto_glossary || spec.summary_short || spec.summary_detailed
            || (spec.translate && !local_tr) || (spec.dub && !local_dub) {
            ctx.note(t("whisper.no_key_ai").into());
        }
        spec_ai.proofread = false;
        spec_ai.auto_glossary = false;
        spec_ai.translate = spec.translate && local_tr;
        spec_ai.dub = spec.dub && local_dub;
        spec_ai.dub_opts.voice_design = false;
        spec_ai.summary_short = false;
        spec_ai.summary_detailed = false;
    }
    let spec = &spec_ai;
    for n in &spec.notes {
        ctx.note(n.clone());
    }
    let client = Client::new(key).with_cancel(ctx.cancel.clone());
    // назва й тека
    let title = match &spec.source {
        Source::File(p) => p.file_stem().and_then(|s| s.to_str()).unwrap_or("audio").to_string(),
        Source::Url(u) => u.clone(),
        Source::Text { title, .. } => title.clone(),
    };
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M");
    let mut folder = spec.folder.clone().unwrap_or_else(|| spec.out_root.join("Transcripts").join(format!("{stamp}_{}", slug(&title))));
    let skey = source_key(&spec.source);
    let mut mark = JobMark { source: skey.clone().unwrap_or_default(), ..Default::default() };
    if let Some(dir) = spec.restart_dir.as_ref().filter(|d| d.is_dir()) {
        // перезапуск у теці попереднього запуску (і завершеного теж)
        folder = dir.clone();
        if let Some(m) = JobMark::load(dir) { mark = m; }
        mark.done = false;
    } else if let (true, None, Some(k)) = (spec.resume, &spec.folder, &skey) {
        if let Some((dir, m)) = find_unfinished(&spec.out_root, k) {
            let what = if m.title.is_empty() { m.url.clone() } else { m.title.clone() };
            ctx.note(tf("wf.resumed", &[&dir.file_name().unwrap_or_default().to_string_lossy(), &what]));
            folder = dir;
            mark = m;
        }
    }
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    if !spec.redo_from.is_empty() {
        invalidate_from(&folder, &mut mark, &spec.redo_from);
        ctx.note(tf("wf.redo_from", &[&t(&format!("wf.{}", spec.redo_from))]));
    }
    if skey.is_some() {
        mark.save(&folder);
    }
    // підписи налаштувань: результат етапу береться з попереднього запуску лише за тих самих налаштувань
    let asr_sig = format!("{}|{}|{}|{}|{}|{}|{}", spec.engine, if spec.engine == "whisper" { &spec.whisper_model } else { spec.asr() },
                          spec.diarization, spec.timestamps, spec.smart, spec.language_codes.join(","), spec.vocabulary.join(","));
    let proof_sig = format!("{}|{}|{}|{}|{asr_sig}", spec.proof(), spec.thinking, spec.search, spec.auto_glossary);
    ctx.st.lock().unwrap().folder = Some(folder.clone());
    let tmp = folder.join("_work");

    let mut media_input: Option<PathBuf> = None;
    let mut transcript = if let Source::Text { transcript, .. } = &spec.source {
        transcript.clone()
    } else {
        // 1. джерело
        let (input, info) = match &spec.source {
            Source::Url(_) if mark.media.as_ref().is_some_and(|m| m.is_file()) => {
                let p = mark.media.clone().unwrap();
                ctx.step("download", crate::vtx::StepState::Done);
                ctx.step_note("download", if mark.title.is_empty() { t("wf.reused").into() } else { format!("{} · {}", t("wf.reused"), mark.title) });
                (p, MediaInfo { title: mark.title.clone(), description: mark.description.clone(), uploader: mark.uploader.clone(),
                                url: mark.url.clone(), duration_s: mark.duration_s })
            }
            Source::Url(u) => {
                ctx.stage(t("trn.st_download").into(), 0.0);
                ctx.step("download", crate::vtx::StepState::Running);
                let (p, mi) = media::download(u, &tmp, spec.dub, ctx.cancel, &|p, s| {
                    ctx.progress(p * 0.15);
                    ctx.step_progress("download", p);
                    if !s.is_empty() { ctx.st.lock().unwrap().stage = format!("{} {s}", t("trn.st_download")); }
                })?;
                ctx.note(tf("trn.downloaded", &[&mi.title, &(std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) / 1_048_576)]));
                ctx.step("download", crate::vtx::StepState::Done);
                ctx.step_note("download", format!("{} MB · {}", std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) / 1_048_576, mi.title));
                if spec.dub || spec.keep_audio {
                    mark.media = Some(p.clone());
                    (mark.title, mark.url, mark.uploader, mark.description, mark.duration_s) =
                        (mi.title.clone(), mi.url.clone(), mi.uploader.clone(), mi.description.clone(), mi.duration_s);
                    mark.save(&folder);
                }
                (p, mi)
            }
            Source::File(p) => (p.clone(), MediaInfo { title: title.clone(), ..Default::default() }),
            Source::Text { .. } => unreachable!(),
        };
        ctx.check()?;
        let title = if info.title.is_empty() { title.clone() } else { info.title.clone() };
        let total = media::duration(&input).unwrap_or(info.duration_s);
        let reused = (mark.asr_sig == asr_sig || mark.asr_sig == LEGACY).then(|| load_transcript(&folder.join("transcript.json"))).flatten();
        ctx.step("asr", crate::vtx::StepState::Running);
        ctx.step_note("asr", hms(total));
        if let Some(tr) = reused {
            ctx.note(t("wf.reused_asr").into());
            media_input = Some(input.clone());
            tr
        } else if local {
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
            ctx.step_progress("asr", 0.2 + 0.8 * i as f32 / n as f32);
            let file = client.upload(part, media::SPEECH_MIME).map_err(|e| e.to_string())?;
            let res = client.transcribe(spec.asr(), &file, &cfg);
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
    ctx.step("asr", crate::vtx::StepState::Done);
    ctx.step_note("asr", tf("wf.segments", &[&transcript.segments.len(), &hms(transcript.duration_s)]));
    if skey.is_some() && mark.asr_sig != asr_sig {
        mark.asr_sig = asr_sig.clone();
        mark.save(&folder);
    }

    // 3a. глосарій термінів цього відео, пауза для перевірки, межа витрат
    let translating = spec.translate || spec.dub;
    let src_lang = detect_lang(&transcript, &spec.language_codes);
    let mut extra_instruction = String::new();
    let mut vocabulary = spec.vocabulary.clone();
    if translating && spec.auto_glossary && src_lang != spec.target_lang {
        ctx.check()?;
        ctx.step("glossary", crate::vtx::StepState::Running);
        ctx.stage(t("wf.st_glossary").into(), 0.71);
        let mut topic = format!("{}\n{}", transcript.title, spec.context);
        if let Ok(meta) = std::fs::read_to_string(folder.join("source_info.txt")) {
            topic.push_str(&format!("\n{}", meta.chars().take(3000).collect::<String>()));
        }
        let path = folder.join(format!("glossary_{src_lang}-{}.txt", spec.target_lang));
        let prior = mark.glossary.as_ref().filter(|g| **g == path && path.is_file()).is_some();
        // перезапуск з перевірки: глосарій той самий (з вашими правками), перевірка наново
        let redo_review = spec.redo_from == "review";
        let built = if prior {
            ctx.note(t("wf.reused_glossary").into());
            if !redo_review {
                ctx.step("review", crate::vtx::StepState::Done);
                ctx.step_note("review", t("wf.reused").into());
            }
            Ok((std::fs::read_to_string(&path).unwrap_or_default(), 0, (0, 0)))
        } else {
            refine::build_glossary(&client, &spec.gloss_model, &topic, &src_lang, &spec.target_lang, &transcript.plain_text(),
                                   spec.gloss_search, 150)
        };
        match built {
            Ok((text, n, used)) => {
                ctx.tokens(used.0, used.1);
                std::fs::write(&path, text).map_err(|e| e.to_string())?;
                ctx.files(vec![path.clone()]);
                ctx.step("glossary", crate::vtx::StepState::Done);
                ctx.step_note("glossary", tf("wf.terms", &[&n]));
                if prior && !redo_review {
                    ctx.step_note("glossary", t("wf.reused").into());
                } else if spec.auto_mode {
                    // автоматична перевірка глосарія моделлю замість людини
                    ctx.check()?;
                    ctx.step("review", crate::vtx::StepState::Running);
                    ctx.stage(t("wf.st_ai_review").into(), 0.72);
                    let current = std::fs::read_to_string(&path).unwrap_or_default();
                    match refine::review_glossary(&client, &spec.gloss_model, &current, &transcript.plain_text(), &src_lang, &spec.target_lang) {
                        Ok((fixed, changed, used)) => {
                            ctx.tokens(used.0, used.1);
                            if changed > 0 {
                                let _ = std::fs::write(folder.join(format!("glossary_{src_lang}-{}_draft.txt", spec.target_lang)), &current);
                                std::fs::write(&path, fixed).map_err(|e| e.to_string())?;
                            }
                            ctx.step_note("review", tf("wf.ai_fixed", &[&changed]));
                            ctx.step("review", crate::vtx::StepState::Done);
                        }
                        Err(e) => {
                            ctx.check()?;
                            ctx.note(tf("wf.ai_review_failed", &[&e]));
                            ctx.step("review", crate::vtx::StepState::Failed);
                        }
                    }
                } else if spec.gloss_pause {
                    ctx.stage(t("wf.st_review").into(), 0.72);
                    ctx.note(t("wf.review_note").into());
                    ctx.wait("review", Some(path.clone()))?;
                }
                if skey.is_some() && !prior {
                    mark.glossary = Some(path.clone());
                    mark.save(&folder);
                }
                let (instr, info) = crate::config::build_instruction(&crate::config::InstructionInput {
                    src: &src_lang, tgt: &spec.target_lang, glossary_left: &src_lang, text: "", glossary: "", file: &path.display().to_string(),
                });
                ctx.step_note("glossary", tf("wf.terms", &[&(info.terms + info.keep)]));
                extra_instruction = instr;
                if let Ok(txt) = std::fs::read_to_string(&path) {
                    for (a, _) in txt.lines().filter_map(crate::config::parse_glossary_line) {
                        if !a.starts_with('[') && !vocabulary.contains(&a) {
                            vocabulary.push(a);
                        }
                    }
                }
            }
            Err(e) => {
                ctx.check()?;
                ctx.step("glossary", crate::vtx::StepState::Failed);
                ctx.note(tf("wf.glossary_failed", &[&e]));
                ctx.step("review", crate::vtx::StepState::Skipped);
            }
        }
    }
    if translating && spec.cost_limit > 0.0 && media_input.is_some() {
        let est = spec.cost_per_min * transcript.duration_s / 60.0;
        ctx.st.lock().unwrap().cost_estimate = est;
        ctx.step_note("cost", format!("≈ USD {est:.2}"));
        if est > spec.cost_limit && spec.auto_mode {
            ctx.step("cost", crate::vtx::StepState::Failed);
            return Err(tf("wf.cost_stop", &[&format!("{est:.2}"), &format!("{:.2}", spec.cost_limit)]));
        } else if est > spec.cost_limit {
            ctx.stage(tf("wf.st_cost", &[&format!("{est:.2}"), &format!("{:.2}", spec.cost_limit)]), 0.73);
            ctx.wait("cost", None)?;
        } else {
            ctx.step("cost", crate::vtx::StepState::Done);
        }
    }

    // 4. розумна вичитка
    let mut context = spec.context.clone();
    if let Ok(meta) = std::fs::read_to_string(folder.join("source_info.txt")) {
        context = format!("{context}\n\nSource metadata:\n{meta}");
    }
    let prior_proof = if spec.proofread && (mark.proof_sig == proof_sig || mark.proof_sig == LEGACY) {
        load_transcript(&folder.join("transcript_corrected.json"))
    } else {
        None
    };
    let text_for_summary = if let Some(c) = prior_proof {
        ctx.note(t("wf.reused_proof").into());
        ctx.step("proofread", crate::vtx::StepState::Done);
        ctx.step_note("proofread", t("wf.reused").into());
        c
    } else if spec.proofread {
        ctx.check()?;
        ctx.step("proofread", crate::vtx::StepState::Running);
        ctx.stage(t("trn.st_context").into(), 0.72);
        let opts = refine::Opts { model: spec.proof().to_string(), thinking: spec.thinking.clone(), search: spec.search };
        let res = refine::proofread(&client, &opts, &transcript, &context, &vocabulary, &|i, n| {
            ctx.stage(tf("trn.st_proof", &[&i, &n]), 0.75 + 0.1 * i as f32 / n.max(1) as f32);
            ctx.step_progress("proofread", i as f32 / n.max(1) as f32);
        }, ctx.cancel);
        // вичитка не обов'язкова: якщо модель не впоралась, ідемо далі з розпізнаним текстом
        let (corrected, report_md, used) = match res {
            Ok(x) => x,
            Err(e) => {
                ctx.check()?;
                ctx.note(tf("wf.proof_failed", &[&e.to_string()]));
                ctx.step("proofread", crate::vtx::StepState::Failed);
                ctx.step_note("proofread", t("wf.proof_skipped").into());
                (transcript.clone(), String::new(), (0, 0))
            }
        };
        let proof_ok = !report_md.is_empty() || used != (0, 0);
        ctx.tokens(used.0, used.1);
        let mut f = corrected.save(&folder, "_corrected");
        let p = folder.join("corrections.md");
        if std::fs::write(&p, &report_md).is_ok() { f.push(p); }
        ctx.files(f);
        ctx.st.lock().unwrap().preview = corrected.to_txt().chars().take(20_000).collect();
        if proof_ok {
            ctx.step("proofread", crate::vtx::StepState::Done);
            if skey.is_some() {
                mark.proof_sig = proof_sig.clone();
                mark.save(&folder);
            }
        }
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
            let opts = refine::Opts { model: spec.translator().to_string(), thinking: spec.thinking.clone(), search: false };
            let mut instruction = spec.profile.instruction(&src, &tgt);
            if !extra_instruction.is_empty() {
                if !instruction.is_empty() {
                    instruction.push_str("\n\n");
                }
                instruction.push_str(&extra_instruction);
            }
            ctx.step("translate", crate::vtx::StepState::Running);
            ctx.stage(tf("trn.st_translate", &[&src.to_uppercase(), &tgt.to_uppercase()]), 0.86);
            // хід перекладу: скільки частин готово, скільки минуло; оновлюється щосекунди, навіть поки модель думає
            let (done_n, total_n, finished) = (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), AtomicBool::new(false));
            let t_start = std::time::Instant::now();
            let show = |i: usize, n: usize, log: bool| {
                let el = t_start.elapsed().as_secs();
                let el = format!("{}:{:02}", el / 60, el % 60);
                if n == 0 { return; }
                let line = tf("trn.st_translate_n", &[&src.to_uppercase(), &tgt.to_uppercase(), &i, &n, &el]);
                let pr = 0.86 + 0.04 * i as f32 / n as f32;
                if log { ctx.stage(line, pr) } else { ctx.stage_quiet(line, pr) }
                ctx.step_progress("translate", i as f32 / n as f32);
                ctx.step_note("translate", tf("wf.parts", &[&i, &n, &el]));
            };
            let prog = |i: usize, n: usize| {
                done_n.store(i, Ordering::Relaxed);
                total_n.store(n, Ordering::Relaxed);
                show(i, n, true);
            };
            let translated = std::thread::scope(|sc| {
            sc.spawn(|| {
                while !finished.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(1000));
                    if finished.load(Ordering::Relaxed) || ctx.cancel.load(Ordering::Relaxed) { break; }
                    show(done_n.load(Ordering::Relaxed), total_n.load(Ordering::Relaxed), false);
                }
            });
            let r = (|| -> Result<_, String> { Ok(if spec.translate_engine == "local" {
                crate::vtx::translate_local(&spec.local_llm_url, &spec.local_llm_model, &text_for_summary, &src, &tgt, &instruction, &prog, ctx.cancel)
                    .map_err(|e| tf("wf.local_failed", &[&spec.local_llm_url, &e]))?
            } else {
                let r = crate::dub::translate_cached(&client, &opts, &text_for_summary, &src, &tgt, &instruction, &context, spec.dub,
                    spec.review, Some(&tmp.join("translate")), &prog, ctx.cancel)
                    .map_err(|e| tf("wf.translate_failed", &[&e]))?;
                ctx.tokens(r.used.0, r.used.1);
                if r.cached > 0 {
                    ctx.note(tf("wf.reused_chunks", &[&r.cached]));
                }
                if r.missing > 0 {
                    ctx.note(tf("wf.missing_segments", &[&r.missing]));
                }
                if r.review_failed > 0 {
                    ctx.note(tf("wf.review_partial", &[&r.review_failed]));
                }
                r.transcript
            }) })();
            finished.store(true, Ordering::Relaxed);
            r
            })?;
            ctx.step("translate", crate::vtx::StepState::Done);
            ctx.files(translated.save(&folder, &format!("_{tgt}")));
            if spec.dub {
                if !translated.timed {
                    ctx.note(t("trn.dub_needs_time").into());
                } else if let Some(orig) = media_input.as_ref().filter(|p| p.is_file()) {
                    let mut dub_opts = spec.dub_opts.clone();
                    if dub_opts.voice_design && dub_opts.engine != "local" {
                        ctx.step("voices", crate::vtx::StepState::Running);
                        ctx.stage(t("wf.st_voices").into(), 0.9);
                        match crate::dub::design_voices(&client, spec.voicer(), &dub_opts.tts_model, &text_for_summary, orig, &tgt,
                                                        &tmp.join("voices"), &|i, n| ctx.step_progress("voices", i as f32 / n.max(1) as f32), ctx.cancel) {
                            Ok((v, notes)) => {
                                if !notes.is_empty() {
                                    let p = folder.join("voices.txt");
                                    if std::fs::write(&p, &notes).is_ok() { ctx.files(vec![p]); }
                                }
                                ctx.step_note("voices", tf("wf.voices_made", &[&v.len()]));
                                if v.is_empty() {
                                    ctx.note(t("wf.voices_fallback").into());
                                }
                                dub_opts.designed = v;
                                ctx.step("voices", crate::vtx::StepState::Done);
                            }
                            Err(e) => {
                                ctx.check()?;
                                ctx.note(tf("wf.voices_failed", &[&e]));
                                ctx.step("voices", crate::vtx::StepState::Failed);
                            }
                        }
                    }
                    ctx.step("tts", crate::vtx::StepState::Running);
                    ctx.stage(t("trn.st_tts").into(), 0.9);
                    let wav = tmp.join(format!("dub_{tgt}.wav"));
                    let n = translated.segments.len();
                    let (_, tts_failed) = crate::dub::synthesize(&client, &dub_opts, &translated, &wav, &tmp.join("tts"),
                        &|i, _, bad| {
                            let msg = if bad > 0 { tf("trn.st_tts_nf", &[&i, &n, &bad]) } else { tf("trn.st_tts_n", &[&i, &n]) };
                            // у журнал етапу раз на 50 фраз, рядок стану й картка етапу щоразу
                            if i % 50 == 0 || i == n { ctx.stage(msg, 0.9 + 0.07 * i as f32 / n.max(1) as f32); }
                            else { ctx.stage_quiet(msg, 0.9 + 0.07 * i as f32 / n.max(1) as f32); }
                            ctx.step_progress("tts", i as f32 / n.max(1) as f32);
                            ctx.step_note("tts", if bad > 0 { format!("{i} / {n} · ✗ {bad}") } else { format!("{i} / {n}") });
                        }, ctx.cancel).map_err(|e| if dub_opts.engine == "local" { tf("wf.local_failed", &[&dub_opts.local_url, &e]) } else { e })?;
                    if tts_failed > 0 {
                        ctx.note(tf("wf.tts_partial", &[&tts_failed]));
                        ctx.step_note("tts", tf("wf.tts_partial", &[&tts_failed]));
                    }
                    ctx.step("tts", crate::vtx::StepState::Done);
                    ctx.check()?;
                    ctx.step("background", crate::vtx::StepState::Running);
                    let background = if spec.bg_separate {
                        ctx.stage(t("trn.st_stems").into(), 0.97);
                        match crate::stems::background(orig, &tmp, &|p| {
                            ctx.stage(tf("trn.st_stems_p", &[&format!("{:.0}", p * 100.0)]), 0.97);
                            ctx.step_progress("background", p);
                        }, ctx.cancel) {
                            Ok(b) => Some(b),
                            Err(e) => {
                                ctx.check()?;
                                ctx.note(tf("trn.stems_failed", &[&e]));
                                ctx.step_note("background", t("wf.ducked").into());
                                None
                            }
                        }
                    } else { None };
                    ctx.step("background", crate::vtx::StepState::Done);
                    ctx.step("mux", crate::vtx::StepState::Running);
                    ctx.stage(t("trn.st_mux").into(), 0.98);
                    let video = crate::dub::has_video(orig);
                    let srt = folder.join(format!("transcript_{tgt}.srt"));
                    let base = folder.join(format!("{}_{tgt}", slug(&text_for_summary.title)));
                    let out = crate::dub::mux(orig, &wav, srt.is_file().then_some(srt.as_path()), &base, spec.bg_volume,
                                              spec.keep_original_track, video, &src, &tgt, background.as_deref())?;
                    ctx.note(tf("trn.dub_done", &[&out.file_name().unwrap_or_default().to_string_lossy()]));
                    ctx.step("mux", crate::vtx::StepState::Done);
                    ctx.files(vec![out]);
                    if skey.is_some() {
                        mark.done = true;
                        mark.save(&folder);
                    }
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
        ctx.step("summary", crate::vtx::StepState::Running);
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
    if skey.is_some() && !mark.done {
        mark.done = true;
        mark.save(&folder);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn restart_from_stage_drops_only_later_results() {
        use super::*;
        let dir = std::env::temp_dir().join(format!("strila-redo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("_work/translate")).unwrap();
        std::fs::create_dir_all(dir.join("_work/tts")).unwrap();
        let base = JobMark { asr_sig: "a".into(), proof_sig: "p".into(), glossary: Some(dir.join("g.txt")), done: true, ..Default::default() };
        let mut m = base.clone();
        invalidate_from(&dir, &mut m, "translate");
        assert_eq!((m.asr_sig.as_str(), m.proof_sig.as_str(), m.glossary.is_some(), m.done), ("a", "p", true, false));
        assert!(!dir.join("_work/translate").exists() && !dir.join("_work/tts").exists());
        let mut m = base.clone();
        invalidate_from(&dir, &mut m, "review");
        assert_eq!((m.asr_sig.as_str(), m.proof_sig.as_str(), m.glossary.is_some()), ("a", "", true));
        let mut m = base.clone();
        invalidate_from(&dir, &mut m, "asr");
        assert_eq!((m.asr_sig.as_str(), m.proof_sig.as_str(), m.glossary.is_some()), ("", "", false));
        let _ = std::fs::remove_dir_all(&dir);
    }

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

    #[test]
    fn pause_resumes_and_marks_step() {
        let spec = JobSpec { source: Source::Text { title: "T".into(), transcript: Transcript::default() }, translate: true,
                             auto_glossary: true, gloss_pause: true, ..Default::default() };
        let st = Mutex::new(JobState { steps: crate::vtx::plan(&spec), ..Default::default() });
        assert!(st.lock().unwrap().steps.iter().any(|s| s.id == "review"));
        let (cancel, resume) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
        std::thread::scope(|sc| {
            let ctx = Ctx { st: &st, cancel: &cancel, resume: &resume };
            sc.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(300));
                assert_eq!(st.lock().unwrap().waiting.as_deref(), Some("review"));
                resume.store(true, Ordering::Relaxed);
            });
            ctx.wait("review", None).unwrap();
        });
        let g = st.lock().unwrap();
        assert!(g.waiting.is_none());
        assert_eq!(g.steps.iter().find(|s| s.id == "review").unwrap().state, crate::vtx::StepState::Done);
    }

    #[test]
    fn local_translation_job_tracks_steps() {
        let url = crate::vtx::tests::fake_server();
        let dir = std::env::temp_dir().join(format!("strila_vt_{}", std::process::id()));
        let tr = Transcript { title: "Demo".into(), language: "en".into(), timed: true, duration_s: 3.0, source: String::new(),
                              segments: vec![Segment { start: 0.0, end: 2.0, speaker: String::new(), text: "Hello there.".into() }] };
        let spec = JobSpec { source: Source::Text { title: "Demo".into(), transcript: tr }, out_root: dir.clone(), folder: Some(dir.clone()),
                             translate: true, target_lang: "uk".into(), translate_engine: "local".into(), local_llm_url: url,
                             local_llm_model: "translategemma:12b".into(), ..Default::default() };
        let job = Job::default();
        job.start(spec, "test-key-not-used".into());
        for _ in 0..100 {
            if !job.state.lock().unwrap().running { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let g = job.state.lock().unwrap().clone();
        assert!(g.error.is_none(), "{:?}", g.error);
        let ids: Vec<(&str, crate::vtx::StepState)> = g.steps.iter().map(|s| (s.id, s.state)).collect();
        assert_eq!(ids, vec![("translate", crate::vtx::StepState::Done)]);
        let out = std::fs::read_to_string(dir.join("transcript_uk.txt")).unwrap();
        assert!(out.contains("UK: Hello there."), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Наскрізний конвеєр перекладу відео з підставним Gemini: файл → розпізнавання → глосарій → вичитка →
    /// переклад (з продовженням генерації) → озвучка → відео. Перший запуск падає на перекладі,
    /// другий продовжує з того самого місця й не повторює розпізнавання та глосарій.
    #[test]
    fn video_pipeline_resumes_and_produces_video() {
        use serde_json::{json, Value};
        use std::sync::atomic::{AtomicBool as AB, AtomicUsize, Ordering as O};
        use std::sync::{Arc, OnceLock};
        let Some(ff) = crate::tools::find(crate::tools::Tool::Ffmpeg) else { return };
        let root = std::env::temp_dir().join(format!("strila_e2e_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let video = root.join("demo clip.mp4");
        let ok = std::process::Command::new(&ff).args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=160x120:rate=10",
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", "8", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
            .arg(&video).status().map(|s| s.success()).unwrap_or(false);
        if !ok { return; }

        let fail_translate = Arc::new(AB::new(true));
        let (asr_calls, gloss_calls, tts_calls, hops) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let base_cell: Arc<OnceLock<String>> = Arc::new(OnceLock::new());
        let wav: Vec<u8> = {
            let mut w = std::io::Cursor::new(vec![]);
            let mut ww = hound::WavWriter::new(&mut w, hound::WavSpec { channels: 1, sample_rate: 24000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int }).unwrap();
            for i in 0..12000 { ww.write_sample(((i as f32 * 0.07).sin() * 6000.0) as i16).unwrap(); }
            ww.finalize().unwrap();
            w.into_inner()
        };
        let (ft, ac, gc, tc, hc, bc) = (fail_translate.clone(), asr_calls.clone(), gloss_calls.clone(), tts_calls.clone(), hops.clone(), base_cell.clone());
        let base = crate::testutil::serve(Arc::new(move |req: &str, body: &str| {
            use base64::Engine as _;
            let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let ok = |x: Value| (200u16, x.to_string());
            let text = |t: String| ok(json!({"candidates": [{"content": {"parts": [{"text": t}]}, "finishReason": "STOP"}]}));
            if req.starts_with("POST /upload/v1beta/files") {
                return (200, format!("@@x-goog-upload-url: {}/upload-target\n{{}}", bc.get().unwrap()));
            }
            if req.starts_with("POST /upload-target") {
                return ok(json!({"file": {"name": "files/a1", "uri": "https://example.org/files/a1", "mimeType": "audio/ogg", "state": "ACTIVE"}}));
            }
            if req.starts_with("DELETE") || req.starts_with("GET") {
                return ok(json!({}));
            }
            if v["generationConfig"]["responseModalities"][0] == "AUDIO" {
                tc.fetch_add(1, O::SeqCst);
                return ok(json!({"candidates": [{"content": {"parts": [{"inlineData": {"mimeType": "audio/wav",
                    "data": base64::engine::general_purpose::STANDARD.encode(&wav)}}]}}]}));
            }
            if v["generationConfig"]["audioTranscriptionConfig"].is_object() {
                ac.fetch_add(1, O::SeqCst);
                let seg = |t: &str, a: f64| json!({"text": t, "audioTranscription": {"languageCode": "en-US", "words": [
                    {"word": t.split(' ').next().unwrap(), "startOffset": format!("{a}s"), "endOffset": format!("{}s", a + 0.8)},
                    {"word": t.split(' ').nth(1).unwrap(), "startOffset": format!("{}s", a + 0.9), "endOffset": format!("{}s", a + 1.8)}]}});
                return ok(json!({"candidates": [{"content": {"parts": [seg("Hello world.", 0.5), seg("Solar panels.", 3.0), seg("Thank you.", 5.5)]}}]}));
            }
            let sys = v["systemInstruction"]["parts"][0]["text"].as_str().unwrap_or("");
            let user = v["contents"][0]["parts"][0]["text"].as_str().unwrap_or("").to_string();
            let numbered = |src: &str, f: &dyn Fn(&str) -> String| -> String {
                src.lines().filter_map(|l| {
                    let (n, rest) = l.strip_prefix('[')?.split_once(']')?;
                    let n: usize = n.parse().ok()?;
                    Some(format!("[{n}] {}\n", f(rest.trim())))
                }).collect()
            };
            if sys.contains("terminologist preparing glossaries") {
                gc.fetch_add(1, O::SeqCst);
                return text(json!({"terms": [{"src": "solar panel", "tgt": "сонячна панель"}]}).to_string());
            }
            if sys.contains("senior conference translator") {
                if ft.load(O::SeqCst) {
                    return (400, json!({"error": {"code": 400, "message": "boom", "status": "INVALID_ARGUMENT"}}).to_string());
                }
                let segs = user.split("Segments:\n").nth(1).unwrap_or("").to_string();
                let out = numbered(&segs, &|_| "переклад фрази".into());
                // довга генерація: перша частина з токеном продовження, решта після нього
                if v["continuationToken"].is_null() {
                    hc.fetch_add(1, O::SeqCst);
                    let cut = out.find('\n').map(|i| i + 1).unwrap_or(out.len());
                    return ok(json!({"candidates": [{"content": {"parts": [{"text": &out[..cut]}]}, "finishReason": "CONTINUATION", "continuationToken": "tok"}]}));
                }
                let cut = out.find('\n').map(|i| i + 1).unwrap_or(out.len());
                return text(out[cut..].to_string());
            }
            if sys.contains("correct ASR transcripts") {
                return text(numbered(&user, &|t| t.to_string()));
            }
            text("{}".into())
        }));
        base_cell.set(base.clone()).unwrap();
        *crate::genai::TEST_BASE.lock().unwrap() = Some(base);

        let spec = JobSpec { source: Source::File(video.clone()), out_root: root.clone(), timestamps: true, proofread: true, translate: true,
            dub: true, target_lang: "uk".into(), auto_glossary: true, gloss_model: "m".into(), text_model: "m".into(), resume: true,
            dub_opts: crate::dub::DubOpts { tts_model: "tts".into(), voice: "Kore".into(), max_speed: 1.3, engine: "gemini".into(), ..Default::default() },
            ..Default::default() };
        let go = |spec: &JobSpec| -> (Result<(), String>, JobState) {
            let st = Mutex::new(JobState { steps: crate::vtx::plan(spec), ..Default::default() });
            let (c, r) = (Arc::new(AtomicBool::new(false)), AtomicBool::new(false));
            let res = run(spec, "test-key", &Ctx { st: &st, cancel: &c, resume: &r });
            (res, st.into_inner().unwrap())
        };
        // 1. переклад падає: відео немає, але розпізнавання, глосарій і вичитка збережені
        let (r1, s1) = go(&spec);
        let err = r1.unwrap_err();
        assert!(err.contains("boom"), "{err}");
        let folder = s1.folder.clone().unwrap();
        assert!(folder.join("transcript.json").is_file() && folder.join("transcript_corrected.json").is_file());
        assert!(!JobMark::load(&folder).unwrap().done);
        assert_eq!((asr_calls.load(O::SeqCst), gloss_calls.load(O::SeqCst)), (1, 1));
        // 2. повторний запуск продовжує в тій самій теці й доводить до відео
        fail_translate.store(false, O::SeqCst);
        let (r2, s2) = go(&spec);
        crate::genai::TEST_BASE.lock().unwrap().take();
        r2.unwrap_or_else(|e| panic!("{e}\n{}", s2.log.join("\n")));
        assert_eq!(s2.folder.as_ref(), Some(&folder));
        assert_eq!((asr_calls.load(O::SeqCst), gloss_calls.load(O::SeqCst)), (1, 1), "recognition and glossary must be reused");
        assert!(hops.load(O::SeqCst) >= 1, "continuation path was exercised");
        assert!(tts_calls.load(O::SeqCst) >= 3);
        let out: Vec<PathBuf> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with("_uk.mp4") || n.ends_with("_uk.mkv"))).collect();
        assert_eq!(out.len(), 1, "{:?}", std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
        assert!(std::fs::metadata(&out[0]).unwrap().len() > 10_000);
        let tr: Transcript = serde_json::from_str(&std::fs::read_to_string(folder.join("transcript_uk.json")).unwrap()).unwrap();
        assert!(tr.segments.iter().all(|s| s.text == "переклад фрази"), "{:?}", tr.segments);
        assert!(JobMark::load(&folder).unwrap().done);
        assert!(s2.steps.iter().filter(|s| s.id == "mux").all(|s| s.state == crate::vtx::StepState::Done));
        let _ = std::fs::remove_dir_all(&root);
    }
}
