//! Прибирання голосу оригіналу наживо: звук джерела проходить через STRILA, модель DeepFilterNet 3 виділяє
//! мовлення, а фон отримуємо відніманням (фон = оригінал − мовлення). Голос і фон змішуються з окремими
//! гучностями й грають на вихід перекладу. Розпізнавання отримує повний оригінал, як і раніше.
//!
//! DeepFilterNet працює на 48 кГц кадрами по 10 мс (480 відліків) і віддає результат із затримкою
//! fft_size − hop_size + lookahead × hop_size = 1440 відліків (30 мс), тож оригінал для віднімання
//! затримуємо на стільки ж.
use crate::audio::{Player, Resampler};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::Duration;

pub const RATE: u32 = 48_000;

/// Відгалуження звуку джерела: моно-відліки та їхня частота.
pub type Tap = Arc<dyn Fn(&[f32], u32) + Send + Sync>;

/// Чи є в цій збірці модель (функція `voice-removal`).
pub const AVAILABLE: bool = cfg!(feature = "voice-removal");

/// Гучності, які можна змінювати під час роботи.
pub struct Gains {
    voice: AtomicU32,
    bg: AtomicU32,
}

impl Gains {
    pub fn new(voice: f32, bg: f32) -> Arc<Self> {
        Arc::new(Self { voice: AtomicU32::new(voice.to_bits()), bg: AtomicU32::new(bg.to_bits()) })
    }
    pub fn set(&self, voice: f32, bg: f32) {
        self.voice.store(voice.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
        self.bg.store(bg.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }
    pub fn get(&self) -> (f32, f32) {
        (f32::from_bits(self.voice.load(Ordering::Relaxed)), f32::from_bits(self.bg.load(Ordering::Relaxed)))
    }
}

/// Модель, що виділяє мовлення з кадру фіксованої довжини.
pub trait Enhancer {
    fn hop(&self) -> usize;
    fn delay(&self) -> usize;
    fn process(&mut self, frame: &[f32], speech: &mut [f32]);
}

/// Розділення потоку на голос і фон із вирівнюванням затримки моделі.
pub struct Separator<E: Enhancer> {
    enh: E,
    pending: Vec<f32>,
    delay_line: VecDeque<f32>,
    speech: Vec<f32>,
}

impl<E: Enhancer> Separator<E> {
    pub fn new(enh: E) -> Self {
        let d = enh.delay();
        let hop = enh.hop();
        Self { enh, pending: Vec::new(), delay_line: VecDeque::from(vec![0.0; d]), speech: vec![0.0; hop] }
    }
    /// Додає відліки 48 кГц і повертає готовий мікс `voice × мовлення + bg × фон`.
    pub fn push(&mut self, x: &[f32], voice: f32, bg: f32) -> Vec<f32> {
        self.pending.extend_from_slice(x);
        let hop = self.enh.hop();
        let mut out = Vec::with_capacity(self.pending.len());
        let mut used = 0;
        while self.pending.len() - used >= hop {
            let frame = &self.pending[used..used + hop];
            self.enh.process(frame, &mut self.speech);
            for (i, &v) in frame.iter().enumerate() {
                self.delay_line.push_back(v);
                let orig = self.delay_line.pop_front().unwrap_or(0.0);
                let s = self.speech[i];
                out.push((voice * s + bg * (orig - s)).clamp(-1.0, 1.0));
            }
            used += hop;
        }
        self.pending.drain(..used);
        out
    }
}

#[cfg(feature = "voice-removal")]
pub struct DeepFilter {
    m: df::tract::DfTract,
    inp: ndarray::Array2<f32>,
    out: ndarray::Array2<f32>,
}

#[cfg(feature = "voice-removal")]
impl DeepFilter {
    pub fn new() -> Result<Self, String> {
        let m = df::tract::DfTract::new(df::tract::DfParams::default(), &df::tract::RuntimeParams::default_with_ch(1))
            .map_err(|e| e.to_string())?;
        if m.sr as u32 != RATE {
            return Err(format!("DeepFilterNet: {} Hz", m.sr));
        }
        let hop = m.hop_size;
        Ok(Self { m, inp: ndarray::Array2::zeros((1, hop)), out: ndarray::Array2::zeros((1, hop)) })
    }
}

#[cfg(feature = "voice-removal")]
impl Enhancer for DeepFilter {
    fn hop(&self) -> usize {
        self.m.hop_size
    }
    fn delay(&self) -> usize {
        self.m.fft_size - self.m.hop_size + self.m.lookahead * self.m.hop_size
    }
    fn process(&mut self, frame: &[f32], speech: &mut [f32]) {
        self.inp.row_mut(0).assign(&ndarray::ArrayView1::from(frame));
        if self.m.process(self.inp.view(), self.out.view_mut()).is_ok() {
            speech.copy_from_slice(self.out.row(0).as_slice().unwrap_or(&[]));
        } else {
            speech.fill(0.0);
        }
    }
}

/// Без моделі: увесь звук вважається фоном (голос прибрати неможливо).
pub struct NoModel;
impl Enhancer for NoModel {
    fn hop(&self) -> usize {
        480
    }
    fn delay(&self) -> usize {
        0
    }
    fn process(&mut self, _: &[f32], speech: &mut [f32]) {
        speech.fill(0.0);
    }
}

/// Робочий потік: приймає відгалуження, ресемплює до 48 кГц, розділяє й грає в програвач.
pub struct Passthrough {
    tx: SyncSender<(Vec<f32>, u32)>,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    pub model: &'static str,
}

impl Drop for Passthrough {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Passthrough {
    pub fn start(player: Player, gains: Arc<Gains>) -> Result<Self, String> {
        let (tx, rx) = sync_channel::<(Vec<f32>, u32)>(256);
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<&'static str>();
        let handle = std::thread::Builder::new().name("voice-removal".into()).spawn(move || {
            #[cfg(feature = "voice-removal")]
            {
                match DeepFilter::new() {
                    Ok(m) => {
                        let _ = ready_tx.send("DeepFilterNet 3");
                        return worker(rx, &s2, Separator::new(m), &player, &gains);
                    }
                    Err(e) => log::error!("DeepFilterNet не запустився: {e}"),
                }
            }
            let _ = ready_tx.send("");
            worker(rx, &s2, Separator::new(NoModel), &player, &gains)
        }).map_err(|e| e.to_string())?;
        let model = ready_rx.recv_timeout(Duration::from_secs(20)).unwrap_or("");
        Ok(Self { tx, stop, handle: Some(handle), model })
    }

    /// Відгалуження для джерела: не блокує аудіопотік (якщо обробка не встигає, шматок пропускається).
    pub fn tap(&self) -> Tap {
        let tx = self.tx.clone();
        Arc::new(move |x: &[f32], rate: u32| {
            if let Err(TrySendError::Full(_)) = tx.try_send((x.to_vec(), rate)) {
                log::debug!("voice-removal: черга повна, шматок пропущено");
            }
        })
    }
}

fn worker<E: Enhancer>(rx: Receiver<(Vec<f32>, u32)>, stop: &AtomicBool, mut sep: Separator<E>, player: &Player, gains: &Gains) {
    let mut rs: Option<Resampler> = None;
    while !stop.load(Ordering::Relaxed) {
        let Ok((x, rate)) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
        if rs.as_ref().map(|r| r.in_rate != rate).unwrap_or(true) {
            rs = Some(Resampler::new(rate, RATE));
        }
        let y = if rate == RATE { x } else { rs.as_mut().unwrap().process(&x) };
        let (v, b) = gains.get();
        let out = sep.push(&y, v, b);
        if !out.is_empty() {
            player.feed_f32(&out, RATE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// «Ідеальна» модель для перевірки вирівнювання: мовлення = вхід із затримкою, як у справжньої моделі.
    struct Echo {
        d: usize,
        line: VecDeque<f32>,
    }
    impl Enhancer for Echo {
        fn hop(&self) -> usize {
            480
        }
        fn delay(&self) -> usize {
            self.d
        }
        fn process(&mut self, frame: &[f32], speech: &mut [f32]) {
            for (i, &v) in frame.iter().enumerate() {
                self.line.push_back(v);
                speech[i] = self.line.pop_front().unwrap();
            }
        }
    }

    fn signal(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * 0.013).sin() * 0.5).collect()
    }

    #[test]
    fn background_is_silent_when_everything_is_speech() {
        let d = 1440;
        let mut sep = Separator::new(Echo { d, line: VecDeque::from(vec![0.0; d]) });
        let out = sep.push(&signal(48_000), 0.0, 1.0);
        assert_eq!(out.len(), 48_000);
        assert!(out.iter().all(|v| v.abs() < 1e-6), "оригінал − мовлення має дати тишу, якщо затримки збігаються");
    }

    #[test]
    fn voice_slider_brings_the_speech_back_delayed() {
        let d = 1440;
        let x = signal(9_600);
        let mut sep = Separator::new(Echo { d, line: VecDeque::from(vec![0.0; d]) });
        let out = sep.push(&x, 1.0, 0.0);
        for i in d..out.len() {
            assert!((out[i] - x[i - d]).abs() < 1e-6);
        }
    }

    #[test]
    fn without_a_model_everything_is_background() {
        let x = signal(4_800);
        let mut sep = Separator::new(NoModel);
        let out = sep.push(&x, 1.0, 0.5);
        assert!(out.iter().zip(&x).all(|(o, i)| (o - i * 0.5).abs() < 1e-6));
    }

    #[test]
    fn keeps_partial_frames_for_the_next_call() {
        let mut sep = Separator::new(NoModel);
        assert!(sep.push(&signal(300), 0.0, 1.0).is_empty());
        assert_eq!(sep.push(&signal(300), 0.0, 1.0).len(), 480);
    }

    #[cfg(feature = "voice-removal")]
    #[test]
    fn deepfilter_keeps_a_steady_tone_as_background() {
        // гармонічний «музичний» сигнал без мовлення: має лишитися у фоні майже повністю
        let n = 48_000 * 2;
        let x: Vec<f32> = (0..n).map(|i| {
            let t = i as f32 / 48_000.0;
            0.2 * (2.0 * std::f32::consts::PI * 220.0 * t).sin() + 0.1 * (2.0 * std::f32::consts::PI * 330.0 * t).sin()
        }).collect();
        let mut sep = Separator::new(DeepFilter::new().unwrap());
        let bg = sep.push(&x, 0.0, 1.0);
        let tail = &bg[48_000..];
        let e_bg: f32 = tail.iter().map(|v| v * v).sum();
        let e_x: f32 = x[48_000 - 1440..n - 1440].iter().map(|v| v * v).sum();
        assert!(e_bg > 0.5 * e_x, "фон втратив тон: {e_bg} проти {e_x}");
    }
}

#[cfg(all(test, feature = "voice-removal"))]
mod live_check {
    use super::*;
    fn read(p: &str) -> Option<Vec<f32>> {
        let b = std::fs::read(p).ok()?;
        Some(b[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect())
    }
    /// Справжня суміш мови й музики (48 кГц моно, файли поза репозиторієм): cargo test -- --ignored
    #[test]
    #[ignore]
    fn separates_real_speech_from_music() {
        let (Some(mix), Some(music)) = (read("/tmp/dfaudio/mix.wav"), read("/tmp/dfaudio/music.wav")) else { return };
        let music: Vec<f32> = music.iter().map(|x| x * 0.35).collect();
        let mut sep = Separator::new(DeepFilter::new().unwrap());
        let mut bg = Vec::new();
        for ch in mix.chunks(4410) {
            bg.extend(sep.push(ch, 0.0, 1.0));
        }
        let d = 1440;
        let sdr = |est: &[f32], r: &[f32]| {
            let n = est.len().min(r.len());
            let (s, e): (f64, f64) = (0..n).fold((0.0, 0.0), |(s, e), i| (s + (r[i] as f64).powi(2), e + ((est[i] - r[i]) as f64).powi(2)));
            10.0 * (s / e).log10()
        };
        let before = sdr(&mix, &music);
        let after = sdr(&bg[d..], &music);
        eprintln!("background SDR {before:.1} dB -> {after:.1} dB");
        assert!(after > before + 6.0);
    }
}
