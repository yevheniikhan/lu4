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
}

enum Cmd {
    Say(u64, String, Opts),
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
            self.blocks.lock().unwrap().push(Block { id, text: p.clone(), spoken: String::new(), state: State::Queued });
            let _ = tx.send(Cmd::Say(id, p.clone(), o.clone()));
        }
        // історія не росте безмежно
        let mut b = self.blocks.lock().unwrap();
        let n = b.len();
        if n > 200 { b.drain(..n - 200); }
        parts.len()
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
                    Ok(p) => p,
                    Err(e) => { set(&blocks, &notify, id, |b| b.state = State::Failed(e.to_string())); busy.store(false, Ordering::Relaxed); continue; }
                };
                crate::costs::add(crate::costs::tts(&o.tts_model, spoken.chars().count(), pcm.len() as f64 / 24000.0));
                if cancelled(&blocks, id) { busy.store(false, Ordering::Relaxed); continue; }
                if devs != o.devices {
                    players.clear();
                    streams.clear();
                    devs = o.devices.clone();
                    for d in &devs {
                        match audio::start_player(d, o.volume, 600.0, "speak") {
                            Ok((s, p)) => { streams.push(s); players.push(p); }
                            Err(e) => log::warn!("speak: {d}: {e}"),
                        }
                    }
                }
                if players.is_empty() {
                    set(&blocks, &notify, id, |b| b.state = State::Failed("no output device".into()));
                    busy.store(false, Ordering::Relaxed);
                    continue;
                }
                let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
                for p in &players {
                    p.set_volume(o.volume);
                    p.feed_pcm16(&bytes, 24000);
                }
                let dur = Duration::from_secs_f64(pcm.len() as f64 / 24000.0);
                play_end = play_end.max(Instant::now()) + dur;
                playing.push((id, play_end));
                set(&blocks, &notify, id, |b| b.state = State::Playing);
                busy.store(false, Ordering::Relaxed);
            }
        }
    }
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
}
