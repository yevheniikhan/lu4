//! «Написати й озвучити»: текст, набраний у програмі, звучить голосом Gemini TTS у віртуальному мікрофоні
//! (Zoom, Meet, Teams чують його як вашу мову) і за бажанням у навушниках. Довгий текст ділиться на блоки
//! по реченнях: перший блок звучить, поки готуються наступні. За потреби текст спершу перекладається.

use crate::audio::{self, Player};
use crate::genai::Client;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Найбільша довжина блоку, знаків: короткий блок швидше синтезується й починає звучати.
const BLOCK_CHARS: usize = 220;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Queued,
    Translating,
    Synth,
    Playing,
    Done,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Block {
    pub id: u64,
    /// що написано
    pub text: String,
    /// що прозвучало (переклад або той самий текст)
    pub spoken: String,
    pub state: State,
    /// коли почне звучати (за чергою відтворення) і скільки триває, с
    pub play_at: Option<Instant>,
    pub dur_s: f32,
    /// обвідна гучності для візуалізації (0..1, по 40 мс)
    pub env: Arc<Vec<f32>>,
    /// синтезований звук (для повтору); тримаємо лише для останніх блоків
    pub pcm: Option<Arc<Vec<i16>>>,
    /// лише прослуховування в навушниках, без віртуального мікрофона
    pub listen_only: bool,
}

impl Block {
    fn new(id: u64, text: String, listen_only: bool) -> Self {
        Self { id, text, spoken: String::new(), state: State::Queued, play_at: None, dur_s: 0.0, env: Arc::new(vec![]),
               pcm: None, listen_only }
    }

    /// Частка, що вже прозвучала (0..1), якщо блок звучить саме зараз.
    pub fn progress(&self, now: Instant) -> Option<f32> {
        let at = self.play_at?;
        if now < at || self.dur_s <= 0.0 { return None; }
        let k = now.duration_since(at).as_secs_f32() / self.dur_s;
        (k < 1.0).then_some(k)
    }
}

/// Скільки останніх блоків тримають звук для повтору.
const KEEP_PCM: usize = 30;

/// Обвідна гучності: RMS по 40 мс, нормована до найгучнішого вікна.
pub fn envelope(pcm: &[i16], rate: u32) -> Vec<f32> {
    let win = (rate as usize / 25).max(1);
    let mut v: Vec<f32> = pcm.chunks(win).map(|c| {
        let e = c.iter().map(|&x| (x as f32 / 32768.0).powi(2)).sum::<f32>() / c.len() as f32;
        e.sqrt()
    }).collect();
    let max = v.iter().cloned().fold(0.0f32, f32::max);
    if max > 0.0 { for x in v.iter_mut() { *x = (*x / max).sqrt(); } }
    v
}

/// Налаштування одного озвучення (знімок у мить натискання).
#[derive(Clone, Debug)]
pub struct Opts {
    pub key: String,
    pub tts_model: String,
    pub voice: String,
    pub style: String,
    /// перекласти перед озвученням цією мовою (None: озвучити як є)
    pub translate_to: Option<String>,
    pub text_model: String,
    /// пристрої відтворення (віртуальний мікрофон, навушники)
    pub devices: Vec<String>,
    pub volume: f32,
    /// лише прослухати в навушниках
    pub listen_only: bool,
}

enum Cmd {
    Say(u64, String, Opts),
    /// повтор уже синтезованого звуку
    Play(u64, Arc<Vec<i16>>, Opts),
    Stop,
}

pub struct Speaker {
    pub blocks: Arc<Mutex<Vec<Block>>>,
    tx: Mutex<Option<Sender<Cmd>>>,
    next: AtomicU64,
    busy: Arc<AtomicBool>,
    on_change: Arc<Mutex<Option<Box<dyn Fn() + Send>>>>,
}

impl Default for Speaker {
    fn default() -> Self {
        Self { blocks: Default::default(), tx: Mutex::new(None), next: AtomicU64::new(1), busy: Default::default(),
               on_change: Arc::new(Mutex::new(None)) }
    }
}

/// Розбиття на блоки: абзаци окремо, усередині абзацу речення до BLOCK_CHARS знаків.
pub fn split_blocks(text: &str) -> Vec<String> {
    let mut out = vec![];
    for para in text.split("\n\n").map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|p| !p.is_empty()) {
        let mut cur = String::new();
        let mut sentence = String::new();
        let flush_sentence = |cur: &mut String, sentence: &mut String, out: &mut Vec<String>| {
            let s = sentence.trim().to_string();
            sentence.clear();
            if s.is_empty() { return; }
            if !cur.is_empty() && cur.chars().count() + 1 + s.chars().count() > BLOCK_CHARS {
                out.push(std::mem::take(cur));
            }
            if !cur.is_empty() { cur.push(' '); }
            cur.push_str(&s);
        };
        let chars: Vec<char> = para.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            sentence.push(c);
            let end = matches!(c, '.' | '!' | '?' | '…' | ';') && chars.get(i + 1).is_none_or(|n| n.is_whitespace());
            // дуже довге речення без розділових знаків ріжемо по комі чи пробілу
            let long = sentence.chars().count() >= BLOCK_CHARS && (c == ',' || c == ' ');
            if end || long { flush_sentence(&mut cur, &mut sentence, &mut out); }
        }
        flush_sentence(&mut cur, &mut sentence, &mut out);
        if !cur.is_empty() { out.push(cur); }
    }
    out
}

impl Speaker {
    /// Викликається, коли стан блоків змінюється (перемальовування вікна).
    pub fn set_on_change(&self, f: Box<dyn Fn() + Send>) {
        *self.on_change.lock().unwrap() = Some(f);
    }

    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
            || self.blocks.lock().unwrap().iter().any(|b| matches!(b.state, State::Queued | State::Translating | State::Synth | State::Playing))
    }

    /// Поставити текст у чергу; повертає кількість блоків.
    pub fn say(&self, text: &str, o: Opts) -> usize {
        let parts = split_blocks(text);
        let tx = self.sender();
        for p in &parts {
            let id = self.next.fetch_add(1, Ordering::Relaxed);
            self.blocks.lock().unwrap().push(Block::new(id, p.clone(), o.listen_only));
            let _ = tx.send(Cmd::Say(id, p.clone(), o.clone()));
        }
        // історія не росте безмежно
        let mut b = self.blocks.lock().unwrap();
        let n = b.len();
        if n > 200 { b.drain(..n - 200); }
        parts.len()
    }

    /// Повторити блок, що вже прозвучав (звук не синтезується вдруге).
    pub fn replay(&self, src: u64, o: Opts) -> bool {
        let Some((text, spoken, pcm, env)) = self.blocks.lock().unwrap().iter().find(|b| b.id == src)
            .and_then(|b| Some((b.text.clone(), b.spoken.clone(), b.pcm.clone()?, b.env.clone()))) else { return false };
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut b = Block::new(id, text, o.listen_only);
        b.spoken = spoken;
        b.env = env;
        b.pcm = Some(pcm.clone());
        self.blocks.lock().unwrap().push(b);
        let _ = self.sender().send(Cmd::Play(id, pcm, o));
        true
    }

    /// Блок, що звучить зараз, і яка його частка вже прозвучала.
    pub fn now_playing(&self) -> Option<(Block, f32)> {
        let now = Instant::now();
        self.blocks.lock().unwrap().iter().filter(|b| b.state == State::Playing)
            .find_map(|b| b.progress(now).map(|k| (b.clone(), k)))
    }

    /// Скільки блоків ще чекають (переклад, синтез, черга відтворення).
    pub fn waiting(&self) -> usize {
        let now = Instant::now();
        self.blocks.lock().unwrap().iter().filter(|b| match b.state {
            State::Queued | State::Translating | State::Synth => true,
            State::Playing => b.play_at.is_some_and(|t| t > now),
            _ => false,
        }).count()
    }

    /// Зупинити звучання й скасувати чергу.
    pub fn stop(&self) {
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(Cmd::Stop);
        }
        for b in self.blocks.lock().unwrap().iter_mut() {
            if matches!(b.state, State::Queued | State::Translating | State::Synth | State::Playing) {
                b.state = State::Cancelled;
            }
        }
    }

    pub fn clear_history(&self) {
        self.blocks.lock().unwrap().retain(|b| matches!(b.state, State::Queued | State::Translating | State::Synth | State::Playing));
    }

    fn sender(&self) -> Sender<Cmd> {
        let mut g = self.tx.lock().unwrap();
        if let Some(tx) = g.as_ref() {
            return tx.clone();
        }
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (blocks, busy, notify) = (self.blocks.clone(), self.busy.clone(), self.on_change.clone());
        std::thread::Builder::new().name("speak".into()).spawn(move || worker(rx, blocks, busy, notify)).ok();
        *g = Some(tx.clone());
        tx
    }
}

fn set(blocks: &Mutex<Vec<Block>>, notify: &Mutex<Option<Box<dyn Fn() + Send>>>, id: u64, f: impl FnOnce(&mut Block)) {
    if let Some(b) = blocks.lock().unwrap().iter_mut().find(|b| b.id == id) {
        // скасований блок не оживає
        if b.state != State::Cancelled { f(b); }
    }
    if let Some(n) = notify.lock().unwrap().as_ref() { n(); }
}

fn cancelled(blocks: &Mutex<Vec<Block>>, id: u64) -> bool {
    blocks.lock().unwrap().iter().any(|b| b.id == id && b.state == State::Cancelled)
}

/// Переклад одного блоку: лише текст перекладу, без пояснень.
fn translate(client: &Client, model: &str, text: &str, lang: &str) -> Result<String, String> {
    let system = format!(
        "You translate short spoken remarks for a person who cannot speak right now. Translate the user's text into {}. \
         Keep the meaning, tone and names; keep it natural for speaking aloud. Output only the translation.",
        crate::dub::lang_name(lang));
    client.generate(model, &system, text, false, "low").map(|g| {
        crate::costs::add(crate::costs::tokens(model, g.tokens_in, g.tokens_out));
        g.text.trim().to_string()
    }).map_err(|e| e.to_string())
}

fn worker(rx: mpsc::Receiver<Cmd>, blocks: Arc<Mutex<Vec<Block>>>, busy: Arc<AtomicBool>,
          notify: Arc<Mutex<Option<Box<dyn Fn() + Send>>>>) {
    // потоки відтворення живуть у цьому потоці; перестворюються, коли змінюється набір пристроїв
    let mut streams: Vec<audio::AudioStream> = vec![];
    let mut players: Vec<Player> = vec![];
    let mut devs: Vec<String> = vec![];
    // блоки, що звучать: (id, коли закінчаться)
    let mut playing: Vec<(u64, Instant)> = vec![];
    let mut play_end = Instant::now();
    loop {
        let cmd = rx.recv_timeout(Duration::from_millis(200));
        let now = Instant::now();
        playing.retain(|(id, end)| {
            if *end <= now {
                set(&blocks, &notify, *id, |b| b.state = State::Done);
                false
            } else { true }
        });
        match cmd {
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
            Ok(Cmd::Stop) => {
                for p in &players { p.clear(); }
                playing.clear();
                play_end = Instant::now();
                // решта команд у черзі вже скасовані: пропускаємо їх
                while let Ok(c) = rx.try_recv() {
                    if let Cmd::Say(id, ..) = c { set(&blocks, &notify, id, |b| b.state = State::Cancelled); }
                }
            }
            Ok(Cmd::Say(id, text, o)) => {
                if cancelled(&blocks, id) { continue; }
                busy.store(true, Ordering::Relaxed);
                let client = Client::new(&o.key);
                let spoken = match &o.translate_to {
                    Some(lang) => {
                        set(&blocks, &notify, id, |b| b.state = State::Translating);
                        match translate(&client, &o.text_model, &text, lang) {
                            Ok(t) if !t.is_empty() => t,
                            Ok(_) => { set(&blocks, &notify, id, |b| b.state = State::Failed("empty translation".into())); busy.store(false, Ordering::Relaxed); continue; }
                            Err(e) => { set(&blocks, &notify, id, |b| b.state = State::Failed(e)); busy.store(false, Ordering::Relaxed); continue; }
                        }
                    }
                    None => text.clone(),
                };
                set(&blocks, &notify, id, |b| { b.spoken = spoken.clone(); b.state = State::Synth; });
                let pcm = match client.tts(&o.tts_model, &spoken, &o.voice, &o.style) {
                    Ok(p) => Arc::new(p),
                    Err(e) => { set(&blocks, &notify, id, |b| b.state = State::Failed(e.to_string())); busy.store(false, Ordering::Relaxed); continue; }
                };
                crate::costs::add(crate::costs::tts(&o.tts_model, spoken.chars().count(), pcm.len() as f64 / 24000.0));
                let env = Arc::new(envelope(&pcm, 24000));
                set(&blocks, &notify, id, |b| { b.env = env; b.pcm = Some(pcm.clone()); });
                // звук тримаємо лише для останніх блоків
                {
                    let mut bl = blocks.lock().unwrap();
                    let with: Vec<usize> = bl.iter().enumerate().filter(|(_, b)| b.pcm.is_some()).map(|(i, _)| i).collect();
                    if with.len() > KEEP_PCM { for &i in &with[..with.len() - KEEP_PCM] { bl[i].pcm = None; } }
                }
                play(id, &pcm, &o, &blocks, &notify, &mut devs, &mut streams, &mut players, &mut play_end, &mut playing);
                busy.store(false, Ordering::Relaxed);
            }
            Ok(Cmd::Play(id, pcm, o)) => {
                if cancelled(&blocks, id) { continue; }
                play(id, &pcm, &o, &blocks, &notify, &mut devs, &mut streams, &mut players, &mut play_end, &mut playing);
            }
        }
    }
}

/// Відтворення блоку на вибраних пристроях; блок звучатиме після тих, що вже в черзі.
#[allow(clippy::too_many_arguments)]
fn play(id: u64, pcm: &[i16], o: &Opts, blocks: &Mutex<Vec<Block>>, notify: &Mutex<Option<Box<dyn Fn() + Send>>>,
        devs: &mut Vec<String>, streams: &mut Vec<audio::AudioStream>, players: &mut Vec<Player>, play_end: &mut Instant,
        playing: &mut Vec<(u64, Instant)>) {
    if cancelled(blocks, id) { return; }
    if *devs != o.devices {
        players.clear();
        streams.clear();
        *devs = o.devices.clone();
        for d in devs.iter() {
            match audio::start_player(d, o.volume, 600.0, "speak") {
                Ok((s, p)) => { streams.push(s); players.push(p); }
                Err(e) => log::warn!("speak: {d}: {e}"),
            }
        }
    }
    if players.is_empty() {
        set(blocks, notify, id, |b| b.state = State::Failed("no output device".into()));
        return;
    }
    let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    for p in players.iter() {
        p.set_volume(o.volume);
        p.feed_pcm16(&bytes, 24000);
    }
    let dur = Duration::from_secs_f64(pcm.len() as f64 / 24000.0);
    let start = (*play_end).max(Instant::now());
    *play_end = start + dur;
    playing.push((id, *play_end));
    set(blocks, notify, id, |b| { b.state = State::Playing; b.play_at = Some(start); b.dur_s = dur.as_secs_f32(); });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_paragraphs_and_long_text() {
        assert_eq!(split_blocks("  Hello there.  \n\nSecond one!"), vec!["Hello there.", "Second one!"]);
        let long = "This is a sentence that goes on. ".repeat(12);
        let b = split_blocks(&long);
        assert!(b.len() >= 2, "{b:?}");
        assert!(b.iter().all(|x| x.chars().count() <= BLOCK_CHARS + 40), "{b:?}");
        assert_eq!(b.join(" ").split_whitespace().count(), long.split_whitespace().count());
        assert!(split_blocks("   \n\n ").is_empty());
    }

    #[test]
    fn envelope_is_normalised_and_progress_runs() {
        let pcm: Vec<i16> = (0..24000).map(|i| if i < 12000 { 1000 } else { 8000 }).collect();
        let e = envelope(&pcm, 24000);
        assert_eq!(e.len(), 25);
        assert!((e.iter().cloned().fold(0.0f32, f32::max) - 1.0).abs() < 1e-6);
        assert!(e[0] < e[24]);
        let mut b = Block::new(1, "a".into(), false);
        let t = Instant::now();
        b.play_at = Some(t);
        b.dur_s = 2.0;
        assert!(b.progress(t + Duration::from_secs(1)).is_some_and(|k| (k - 0.5).abs() < 0.01));
        assert!(b.progress(t + Duration::from_secs(3)).is_none());
    }
}
