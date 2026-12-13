//! Звук: пристрої (cpal/WASAPI), захоплення мікрофона чи системного звуку (loopback), файл, ресемплінг,
//! відтворення з контролем відставання, WAV-запис.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const ENGINE_RATE: u32 = 16_000;
pub const CHUNK_SAMPLES: usize = 1_600; // 100 мс

pub struct AudioChunk {
    pub pcm: Vec<u8>, // PCM16 LE mono 16 кГц
    pub level_db: f32,
    pub t: Instant,
}

pub type ChunkSink = Arc<dyn Fn(AudioChunk) + Send + Sync + 'static>;

// ------------------------------------------------------------------ утиліти
pub fn rms_db(x: &[f32]) -> f32 {
    if x.is_empty() {
        return -120.0;
    }
    let s: f64 = x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64;
    (20.0 * s.sqrt().max(1e-6).log10()) as f32
}

/// Автоматичне вирівнювання гучності входу (AGC) для тихого чи нерівного голосу.
/// Працює блоками по 10 мс: оцінює рівень мовлення (швидко вгору, повільно вниз), підсилення росте
/// не швидше 5 дБ/с і лише під час мовлення (паузи й шум не «витягуються»), падає швидко;
/// на виході м'який обмежувач, щоб гучні фрази не кліпували.
pub struct Agc {
    target_db: f32,
    max_gain_db: f32,
    speech_db: f32,
    noise_db: f32,
    gain_db: f32,
    quiet_s: f32,
    warned: bool,
}

impl Agc {
    const BLOCK: usize = 160; // 10 мс при 16 кГц
    const MIN_GAIN_DB: f32 = -12.0;

    pub fn new(target_db: f32, max_gain_db: f32) -> Self {
        Self { target_db, max_gain_db: max_gain_db.max(0.0), speech_db: target_db, noise_db: -70.0, gain_db: 0.0, quiet_s: 0.0, warned: false }
    }

    pub fn gain_db(&self) -> f32 {
        self.gain_db
    }

    /// Обробляє 16-кГц моно. Повертає true один раз, коли голос лишається надто тихим навіть
    /// на максимальному підсиленні (час підказати користувачу про мікрофон).
    pub fn process(&mut self, x: &mut [f32]) -> bool {
        let mut warn = false;
        for block in x.chunks_mut(Self::BLOCK) {
            let lvl = rms_db(block);
            // шумова підлога: швидко вниз, повільно вгору (~1 дБ/с)
            self.noise_db = if lvl < self.noise_db { lvl } else { (self.noise_db + 0.01).min(lvl) };
            let speech = lvl > (self.noise_db + 9.0).max(-65.0);
            let prev = self.gain_db;
            if speech {
                let k = if lvl > self.speech_db { 0.3 } else { 0.02 };
                self.speech_db += (lvl - self.speech_db) * k;
                let desired = (self.target_db - self.speech_db).clamp(Self::MIN_GAIN_DB, self.max_gain_db);
                if desired < self.gain_db {
                    self.gain_db += (desired - self.gain_db) * 0.3;
                } else {
                    self.gain_db += (desired - self.gain_db).min(0.05);
                }
                if self.speech_db + self.max_gain_db < self.target_db - 8.0 {
                    self.quiet_s += 0.01;
                    if self.quiet_s > 4.0 && !self.warned {
                        self.warned = true;
                        warn = true;
                    }
                } else {
                    self.quiet_s = (self.quiet_s - 0.005).max(0.0);
                }
            }
            let (g0, g1) = (10f32.powf(prev / 20.0), 10f32.powf(self.gain_db / 20.0));
            let n = block.len().max(1) as f32;
            for (i, v) in block.iter_mut().enumerate() {
                let g = g0 + (g1 - g0) * (i as f32 / n);
                *v = soft_limit(*v * g);
            }
        }
        warn
    }

    /// Обробка готового фрагмента: PCM і рівень перераховуються.
    pub fn process_chunk(&mut self, c: &mut AudioChunk) -> bool {
        let mut x = pcm16_to_f32(&c.pcm);
        let warn = self.process(&mut x);
        c.pcm = f32_to_pcm16(&x);
        c.level_db = rms_db(&x);
        warn
    }
}

/// М'який обмежувач: до 0.9 без змін, далі плавно до 1.0.
fn soft_limit(v: f32) -> f32 {
    let a = v.abs();
    if a <= 0.9 {
        v
    } else {
        v.signum() * (0.9 + 0.1 * ((a - 0.9) / 0.1).tanh())
    }
}

pub fn f32_to_pcm16(x: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(x.len() * 2);
    for v in x {
        let s = (v.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

pub fn pcm16_to_f32(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect()
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f32, b1: f32, b2: f32, a1: f32, a2: f32,
    z1: f32, z2: f32,
}

impl Biquad {
    fn lowpass(rate: f32, cutoff: f32) -> Self {
        let w0 = 2.0 * std::f32::consts::PI * cutoff / rate;
        let q = std::f32::consts::FRAC_1_SQRT_2;
        let alpha = w0.sin() / (2.0 * q);
        let cos = w0.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - cos) / 2.0 / a0, b1: (1.0 - cos) / a0, b2: (1.0 - cos) / 2.0 / a0,
            a1: -2.0 * cos / a0, a2: (1.0 - alpha) / a0, z1: 0.0, z2: 0.0,
        }
    }
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Потоковий ресемплер: фільтр низьких частот (при зниженні частоти) + кубічна інтерполяція Catmull–Rom.
pub struct Resampler {
    pub in_rate: u32,
    pub out_rate: u32,
    step: f64,
    pos: f64,
    buf: Vec<f32>,
    lp: Vec<Biquad>,
}

impl Resampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        let lp = if out_rate < in_rate {
            let c = out_rate as f32 * 0.45;
            vec![Biquad::lowpass(in_rate as f32, c), Biquad::lowpass(in_rate as f32, c)]
        } else {
            vec![]
        };
        Self { in_rate, out_rate, step: in_rate as f64 / out_rate as f64, pos: 1.0, buf: vec![0.0], lp }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.in_rate == self.out_rate {
            return input.to_vec();
        }
        for &x in input {
            let mut v = x;
            for f in self.lp.iter_mut() {
                v = f.run(v);
            }
            self.buf.push(v);
        }
        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 2);
        let n = self.buf.len() as f64;
        while self.pos + 2.0 < n {
            let i = self.pos.floor() as usize;
            let t = (self.pos - i as f64) as f32;
            let (p0, p1, p2, p3) = (self.buf[i - 1], self.buf[i], self.buf[i + 1], self.buf[i + 2]);
            let y = p1 + 0.5 * t * (p2 - p0 + t * (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3 + t * (3.0 * (p1 - p2) + p3 - p0)));
            out.push(y);
            self.pos += self.step;
        }
        let drop = (self.pos.floor() as usize).saturating_sub(1).min(self.buf.len());
        self.buf.drain(..drop);
        self.pos -= drop as f64;
        out
    }
}

/// Мікшування каналів, підсилення, ресемплінг до 16 кГц і нарізка на 100-мс шматки.
pub struct InputProcessor {
    channels: usize,
    channel_mode: String,
    gain: f32,
    resampler: Resampler,
    pending: Vec<f32>,
    sink: ChunkSink,
    /// відгалуження сирого звуку (моно, частота пристрою) для пропускання оригіналу через STRILA
    tap: Option<crate::voicefx::Tap>,
}

impl InputProcessor {
    pub fn new(rate: u32, channels: usize, channel_mode: &str, gain_db: f32, sink: ChunkSink) -> Self {
        Self {
            channels: channels.max(1),
            channel_mode: channel_mode.to_string(),
            gain: 10f32.powf(gain_db / 20.0),
            resampler: Resampler::new(rate, ENGINE_RATE),
            pending: Vec::with_capacity(CHUNK_SAMPLES * 2),
            sink,
            tap: None,
        }
    }

    pub fn with_tap(mut self, tap: Option<crate::voicefx::Tap>) -> Self {
        self.tap = tap;
        self
    }

    pub fn push_interleaved(&mut self, data: &[f32]) {
        let ch = self.channels;
        if let Some(tap) = &self.tap {
            let raw: Vec<f32> = if ch == 1 { data.to_vec() } else { data.chunks(ch).map(|f| f.iter().sum::<f32>() / f.len() as f32).collect() };
            tap(&raw, self.resampler.in_rate);
        }
        let mono: Vec<f32> = if ch == 1 {
            data.iter().map(|v| v * self.gain).collect()
        } else {
            data.chunks(ch).map(|f| {
                let v = match self.channel_mode.as_str() {
                    "left" => f[0],
                    "right" => f[1.min(f.len() - 1)],
                    _ => f.iter().sum::<f32>() / f.len() as f32,
                };
                v * self.gain
            }).collect()
        };
        let y = self.resampler.process(&mono);
        self.pending.extend_from_slice(&y);
        while self.pending.len() >= CHUNK_SAMPLES {
            let chunk: Vec<f32> = self.pending.drain(..CHUNK_SAMPLES).collect();
            let level = rms_db(&chunk);
            (self.sink)(AudioChunk { pcm: f32_to_pcm16(&chunk), level_db: level, t: Instant::now() });
        }
    }
}

// ------------------------------------------------------------------ пристрої
pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut v: Vec<String> = host.input_devices().map(|it| it.filter_map(|d| d.name().ok()).collect()).unwrap_or_default();
    v.dedup();
    v
}

pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut v: Vec<String> = host.output_devices().map(|it| it.filter_map(|d| d.name().ok()).collect()).unwrap_or_default();
    v.dedup();
    v
}

/// Шукає вихід віртуального аудіокабелю (VB-Audio Cable, VoiceMeeter тощо).
pub fn find_virtual_cable(outputs: &[String]) -> Option<String> {
    let pref = ["cable input", "voicemeeter input", "voicemeeter vaio", "virtual audio", "virtual cable", "vb-audio"];
    pref.iter().find_map(|p| outputs.iter().find(|d| d.to_lowercase().contains(p)).cloned())
}

fn find_device(name: &str, output: bool) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if name.is_empty() {
        return if output { host.default_output_device() } else { host.default_input_device() }
            .ok_or_else(|| "немає пристрою за замовчуванням".to_string());
    }
    let devs: Vec<cpal::Device> = if output {
        host.output_devices().map(|i| i.collect()).unwrap_or_default()
    } else {
        host.input_devices().map(|i| i.collect()).unwrap_or_default()
    };
    if let Some(d) = devs.iter().find(|d| d.name().map(|n| n == name).unwrap_or(false)) {
        return Ok(d.clone());
    }
    let low = name.to_lowercase();
    devs.into_iter()
        .find(|d| d.name().map(|n| n.to_lowercase().contains(&low)).unwrap_or(false))
        .ok_or_else(|| format!("пристрій не знайдено: {name}"))
}

fn err_fn(e: cpal::StreamError) {
    log::warn!("Помилка аудіопотоку: {e}");
}

fn build_input<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, mut proc_: InputProcessor) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut tmp: Vec<f32> = Vec::new();
    dev.build_input_stream(
        cfg,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            tmp.clear();
            tmp.extend(data.iter().map(|s| s.to_sample::<f32>()));
            proc_.push_interleaved(&tmp);
        },
        err_fn,
        None,
    ).map_err(|e| e.to_string())
}

/// Захоплення з пристрою запису. loopback=true: запис того, що грає на пристрої виводу (WASAPI loopback).
pub fn start_input(name: &str, loopback: bool, channel_mode: &str, gain_db: f32, sink: ChunkSink,
                   tap: Option<crate::voicefx::Tap>) -> Result<(AudioStream, String), String> {
    if let Some(src) = pulse_name(name) {
        return start_pulse_input(src, channel_mode, gain_db, sink, tap);
    }
    let dev = find_device(name, loopback)?;
    let dname = dev.name().unwrap_or_default();
    let sc = if loopback { dev.default_output_config() } else { dev.default_input_config() }.map_err(|e| e.to_string())?;
    let cfg: cpal::StreamConfig = sc.config();
    let proc_ = InputProcessor::new(cfg.sample_rate.0, cfg.channels as usize, channel_mode, gain_db, sink).with_tap(tap);
    let stream = match sc.sample_format() {
        cpal::SampleFormat::F32 => build_input::<f32>(&dev, &cfg, proc_),
        cpal::SampleFormat::I16 => build_input::<i16>(&dev, &cfg, proc_),
        cpal::SampleFormat::U16 => build_input::<u16>(&dev, &cfg, proc_),
        cpal::SampleFormat::I32 => build_input::<i32>(&dev, &cfg, proc_),
        cpal::SampleFormat::I8 => build_input::<i8>(&dev, &cfg, proc_),
        cpal::SampleFormat::U8 => build_input::<u8>(&dev, &cfg, proc_),
        cpal::SampleFormat::F64 => build_input::<f64>(&dev, &cfg, proc_),
        other => Err(format!("непідтримуваний формат {other:?}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    log::info!("Вхід: {dname} ({} Гц, {} кан., {:?}, loopback={loopback})", cfg.sample_rate.0, cfg.channels, sc.sample_format());
    Ok((AudioStream::Cpal(stream), dname))
}

// ------------------------------------------------------------------ PulseAudio через parec / pacat
/// Потік звуку: пристрій cpal або процес PulseAudio (для роботи без графічного середовища, у Docker).
pub enum AudioStream {
    Cpal(#[allow(dead_code)] cpal::Stream),
    Pipe(#[allow(dead_code)] PipeHandle),
}

/// Тримає процес parec/pacat; при знищенні зупиняє його.
pub struct PipeHandle {
    child: Option<std::process::Child>,
    stop: Arc<AtomicBool>,
}

impl Drop for PipeHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Назви виду «pulse:<джерело або приймач>» означають PulseAudio.
pub fn pulse_name(name: &str) -> Option<&str> {
    name.strip_prefix("pulse:").map(|n| n.trim()).filter(|n| !n.is_empty())
}

const PULSE_RATE: u32 = 48_000;

fn start_pulse_input(source: &str, channel_mode: &str, gain_db: f32, sink: ChunkSink, tap: Option<crate::voicefx::Tap>) -> Result<(AudioStream, String), String> {
    use std::io::Read;
    let mut child = std::process::Command::new("parec")
        .args([&format!("--device={source}"), "--format=float32le", &format!("--rate={PULSE_RATE}"), "--channels=1",
               "--latency-msec=40", "--client-name=STRILA", "--stream-name=strila-input"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("parec: {e}"))?;
    let mut out = child.stdout.take().ok_or("parec: no stdout")?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let mut proc_ = InputProcessor::new(PULSE_RATE, 1, channel_mode, gain_db, sink).with_tap(tap);
    std::thread::Builder::new().name("pulse-input".into()).spawn(move || {
        let mut buf = vec![0u8; 4 * 960];
        let mut carry: Vec<u8> = Vec::new();
        while !stop2.load(Ordering::Relaxed) {
            match out.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    carry.extend_from_slice(&buf[..n]);
                    let whole = carry.len() / 4 * 4;
                    let samples: Vec<f32> = carry[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                    carry.drain(..whole);
                    proc_.push_interleaved(&samples);
                }
            }
        }
    }).map_err(|e| e.to_string())?;
    log::info!("Вхід: PulseAudio «{source}» ({PULSE_RATE} Гц)");
    Ok((AudioStream::Pipe(PipeHandle { child: Some(child), stop }), format!("pulse:{source}")))
}

fn start_pulse_player(sink_name: &str, volume: f32, max_backlog_s: f32, name: &str) -> Result<(AudioStream, Player), String> {
    use std::io::Write;
    let mut child = std::process::Command::new("pacat")
        .args(["--playback", &format!("--device={sink_name}"), "--format=float32le", &format!("--rate={PULSE_RATE}"),
               "--channels=1", "--latency-msec=60", "--client-name=STRILA", &format!("--stream-name=strila-{name}")])
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("pacat: {e}"))?;
    let mut input = child.stdin.take().ok_or("pacat: no stdin")?;
    let sh = Arc::new(PlayerShared {
        q: Mutex::new(VecDeque::new()),
        resamplers: Mutex::new(Vec::new()),
        volume: AtomicU32::new(volume.to_bits()),
        level: AtomicU32::new((-120.0f32).to_bits()),
        rate: PULSE_RATE,
        max_backlog_s,
        dropped_ms: AtomicU64::new(0),
        device_name: format!("pulse:{sink_name}"),
        name: name.to_string(),
    });
    let stop = Arc::new(AtomicBool::new(false));
    let (sh2, stop2) = (sh.clone(), stop.clone());
    std::thread::Builder::new().name("pulse-output".into()).spawn(move || {
        // 20 мс на блок; запис блокується, коли буфер PulseAudio повний, тож темп задає сам PulseAudio.
        let frames = (PULSE_RATE / 50) as usize;
        let mut bytes = Vec::with_capacity(frames * 4);
        while !stop2.load(Ordering::Relaxed) {
            let vol = f32::from_bits(sh2.volume.load(Ordering::Relaxed));
            let mut sum = 0.0f64;
            let mut got = 0usize;
            bytes.clear();
            {
                let mut q = sh2.q.lock().unwrap();
                for _ in 0..frames {
                    let v = match q.pop_front() { Some(x) => { got += 1; x * vol } None => 0.0 };
                    sum += (v * v) as f64;
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
            let db = if got == 0 { -120.0 } else { (10.0 * (sum / frames as f64).max(1e-12).log10()) as f32 };
            sh2.level.store(db.to_bits(), Ordering::Relaxed);
            if input.write_all(&bytes).is_err() {
                break;
            }
        }
    }).map_err(|e| e.to_string())?;
    log::info!("Вихід «{name}»: PulseAudio «{sink_name}» ({PULSE_RATE} Гц)");
    Ok((AudioStream::Pipe(PipeHandle { child: Some(child), stop }), Player(sh)))
}

// ------------------------------------------------------------------ відтворення
pub struct PlayerShared {
    q: Mutex<VecDeque<f32>>,
    resamplers: Mutex<Vec<(u32, Resampler)>>,
    volume: AtomicU32,
    level: AtomicU32,
    pub rate: u32,
    pub max_backlog_s: f32,
    dropped_ms: AtomicU64,
    pub device_name: String,
    pub name: String,
}

/// Дескриптор програвача (Send). Сам потік cpal живе в потоці, що його створив.
#[derive(Clone)]
pub struct Player(pub Arc<PlayerShared>);

impl Player {
    pub fn set_volume(&self, v: f32) {
        self.0.volume.store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn level_db(&self) -> f32 {
        f32::from_bits(self.0.level.load(Ordering::Relaxed))
    }
    pub fn backlog_s(&self) -> f32 {
        self.0.q.lock().unwrap().len() as f32 / self.0.rate as f32
    }
    pub fn clear(&self) {
        self.0.q.lock().unwrap().clear();
    }
    /// Повертає скільки секунд відкинуто для наздоганяння (якщо було).
    pub fn feed_f32(&self, x: &[f32], rate: u32) -> Option<f32> {
        let y = {
            let mut rs = self.0.resamplers.lock().unwrap();
            let idx = match rs.iter().position(|(r, _)| *r == rate) {
                Some(i) => i,
                None => {
                    rs.push((rate, Resampler::new(rate, self.0.rate)));
                    rs.len() - 1
                }
            };
            rs[idx].1.process(x)
        };
        let mut q = self.0.q.lock().unwrap();
        q.extend(y);
        let limit = (self.0.max_backlog_s * self.0.rate as f32) as usize;
        if limit > 0 && q.len() > limit {
            let drop = q.len() - limit / 2;
            q.drain(..drop);
            let s = drop as f32 / self.0.rate as f32;
            self.0.dropped_ms.fetch_add((s * 1000.0) as u64, Ordering::Relaxed);
            return Some(s);
        }
        None
    }
    pub fn feed_pcm16(&self, b: &[u8], rate: u32) -> Option<f32> {
        self.feed_f32(&pcm16_to_f32(b), rate)
    }
}

fn build_output<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, sh: Arc<PlayerShared>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let ch = cfg.channels as usize;
    dev.build_output_stream(
        cfg,
        move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            let vol = f32::from_bits(sh.volume.load(Ordering::Relaxed));
            let frames = out.len() / ch;
            let mut sum = 0.0f64;
            let mut got = 0usize;
            {
                let mut q = sh.q.lock().unwrap();
                for f in 0..frames {
                    let v = match q.pop_front() {
                        Some(s) => {
                            got += 1;
                            s * vol
                        }
                        None => 0.0,
                    };
                    sum += (v * v) as f64;
                    for c in 0..ch {
                        out[f * ch + c] = T::from_sample(v);
                    }
                }
            }
            let db = if got == 0 { -120.0 } else { (10.0 * (sum / frames.max(1) as f64).max(1e-12).log10()) as f32 };
            sh.level.store(db.to_bits(), Ordering::Relaxed);
        },
        err_fn,
        None,
    ).map_err(|e| e.to_string())
}

pub fn start_player(device: &str, volume: f32, max_backlog_s: f32, name: &str) -> Result<(AudioStream, Player), String> {
    if let Some(sink) = pulse_name(device) {
        return start_pulse_player(sink, volume, max_backlog_s, name);
    }
    let dev = find_device(device, true)?;
    let dname = dev.name().unwrap_or_default();
    let sc = dev.default_output_config().map_err(|e| e.to_string())?;
    let cfg: cpal::StreamConfig = sc.config();
    let sh = Arc::new(PlayerShared {
        q: Mutex::new(VecDeque::new()),
        resamplers: Mutex::new(Vec::new()),
        volume: AtomicU32::new(volume.to_bits()),
        level: AtomicU32::new((-120.0f32).to_bits()),
        rate: cfg.sample_rate.0,
        max_backlog_s,
        dropped_ms: AtomicU64::new(0),
        device_name: dname.clone(),
        name: name.to_string(),
    });
    let stream = match sc.sample_format() {
        cpal::SampleFormat::F32 => build_output::<f32>(&dev, &cfg, sh.clone()),
        cpal::SampleFormat::I16 => build_output::<i16>(&dev, &cfg, sh.clone()),
        cpal::SampleFormat::U16 => build_output::<u16>(&dev, &cfg, sh.clone()),
        cpal::SampleFormat::I32 => build_output::<i32>(&dev, &cfg, sh.clone()),
        cpal::SampleFormat::F64 => build_output::<f64>(&dev, &cfg, sh.clone()),
        other => Err(format!("непідтримуваний формат {other:?}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    log::info!("Вихід «{name}»: {dname} ({} Гц, {} кан.)", cfg.sample_rate.0, cfg.channels);
    Ok((AudioStream::Cpal(stream), Player(sh)))
}

/// Тестовий сигнал 660 Гц, 1 с (у власному потоці).
pub fn play_test_tone(device: String) -> Result<String, String> {
    let (stream, p) = start_player(&device, 0.5, 0.0, "test")?;
    let tone: Vec<f32> = (0..24000).map(|i| {
        let t = i as f32 / 24000.0;
        0.3 * (2.0 * std::f32::consts::PI * 660.0 * t).sin() * ((1.0 - t) * 10.0).min(1.0)
    }).collect();
    p.feed_f32(&tone, 24000);
    std::thread::sleep(Duration::from_millis(1300));
    drop(stream);
    Ok(p.0.device_name.clone())
}

// ------------------------------------------------------------------ файл як джерело
pub struct FileInput {
    pub stop: Arc<AtomicBool>,
    pub finished: Arc<AtomicBool>,
    pub error: Arc<Mutex<Option<String>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl FileInput {
    pub fn start(path: String, looped: bool, channel_mode: String, gain_db: f32, sink: ChunkSink,
                 source_player: Option<Player>, tap: Option<crate::voicefx::Tap>) -> Result<Self, String> {
        if !std::path::Path::new(&path).exists() {
            return Err(crate::i18n::t("err.no_file").into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let (s2, f2, e2) = (stop.clone(), finished.clone(), error.clone());
        let handle = std::thread::Builder::new().name("file-input".into()).spawn(move || {
            let mut proc_opt: Option<InputProcessor> = None;
            let res = decode_loop(&path, looped, &s2, &mut |data: &[f32], rate: u32, ch: usize| {
                if proc_opt.as_ref().map(|p| p.channels != ch || p.resampler.in_rate != rate).unwrap_or(true) {
                    proc_opt = Some(InputProcessor::new(rate, ch, &channel_mode, gain_db, sink.clone()).with_tap(tap.clone()));
                }
                proc_opt.as_mut().unwrap().push_interleaved(data);
                if let Some(p) = &source_player {
                    let mono: Vec<f32> = data.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect();
                    p.feed_f32(&mono, rate);
                }
            });
            if let Err(e) = res {
                *e2.lock().unwrap() = Some(e);
            }
            // хвіст тиші, щоб модель доперекладала
            if let Some(p) = proc_opt.as_mut() {
                let silence = vec![0.0f32; (p.resampler.in_rate / 10) as usize * p.channels];
                for _ in 0..30 {
                    if s2.load(Ordering::Relaxed) {
                        break;
                    }
                    p.push_interleaved(&silence);
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            f2.store(true, Ordering::Relaxed);
        }).map_err(|e| e.to_string())?;
        Ok(Self { stop, finished, error, handle: Some(handle) })
    }
}

impl Drop for FileInput {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn decode_loop(path: &str, looped: bool, stop: &AtomicBool, cb: &mut dyn FnMut(&[f32], u32, usize)) -> Result<(), String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;
    loop {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = std::path::Path::new(path).extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
            .map_err(|e| format!("формат файлу: {e}"))?;
        let mut format = probed.format;
        let track = format.default_track().ok_or("немає аудіодоріжки")?.clone();
        let mut dec = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| format!("кодек: {e}"))?;
        let t0 = Instant::now();
        let mut sent_frames: u64 = 0;
        let mut rate = track.codec_params.sample_rate.unwrap_or(44100);
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(_) => break,
            };
            if packet.track_id() != track.id {
                continue;
            }
            let decoded = match dec.decode(&packet) {
                Ok(d) => d,
                Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
                Err(e) => return Err(e.to_string()),
            };
            let spec = *decoded.spec();
            rate = spec.rate;
            let ch = spec.channels.count();
            let mut sb = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            sb.copy_interleaved_ref(decoded);
            let data = sb.samples();
            // подаємо блоками ~50 мс у реальному часі
            let block = (rate as usize / 20) * ch;
            for part in data.chunks(block.max(ch)) {
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                cb(part, rate, ch);
                sent_frames += (part.len() / ch) as u64;
                let due = t0 + Duration::from_secs_f64(sent_frames as f64 / rate as f64);
                let now = Instant::now();
                if due > now {
                    std::thread::sleep(due - now);
                }
            }
        }
        let _ = rate;
        if !looped {
            return Ok(());
        }
    }
}

// ------------------------------------------------------------------ WAV
pub struct WavRecorder(Mutex<Option<hound::WavWriter<std::io::BufWriter<std::fs::File>>>>);

impl WavRecorder {
    pub fn create(path: &std::path::Path, rate: u32) -> Result<Self, String> {
        let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        Ok(Self(Mutex::new(Some(hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?))))
    }
    pub fn write(&self, pcm: &[u8]) {
        if let Some(w) = self.0.lock().unwrap().as_mut() {
            for c in pcm.chunks_exact(2) {
                let _ = w.write_sample(i16::from_le_bytes([c[0], c[1]]));
            }
        }
    }
    pub fn close(&self) {
        if let Some(w) = self.0.lock().unwrap().take() {
            let _ = w.finalize();
        }
    }
}

#[cfg(test)]
mod tests {
    /// Перевірка шляху PulseAudio (потрібен запущений pulseaudio з приймачем strila_test): STRILA_PULSE_TEST=1 cargo test pulse_roundtrip
    #[test]
    fn pulse_roundtrip() {
        if std::env::var("STRILA_PULSE_TEST").is_err() {
            return;
        }
        let got = Arc::new(Mutex::new(Vec::<f32>::new()));
        let g2 = got.clone();
        let sink: ChunkSink = Arc::new(move |c: AudioChunk| { g2.lock().unwrap().push(c.level_db); });
        let (_in, name) = start_input("pulse:strila_test.monitor", false, "mix", 0.0, sink, None).unwrap();
        assert_eq!(name, "pulse:strila_test.monitor");
        let (_out, p) = start_player("pulse:strila_test", 1.0, 5.0, "t").unwrap();
        let tone: Vec<f32> = (0..48000).map(|i| 0.5 * (i as f32 * 0.05).sin()).collect();
        p.feed_f32(&tone, 48000);
        std::thread::sleep(Duration::from_millis(1500));
        let v = got.lock().unwrap().clone();
        let loud = v.iter().filter(|db| **db > -30.0).count();
        assert!(loud >= 3, "captured levels: {v:?}");
        assert!(p.level_db() < -60.0, "player should be idle after the tone");
    }

    #[test]
    fn virtual_cable_detection() {
        let outs = vec!["Speakers (Realtek)".to_string(), "CABLE Input (VB-Audio Virtual Cable)".to_string()];
        assert_eq!(find_virtual_cable(&outs).as_deref(), Some("CABLE Input (VB-Audio Virtual Cable)"));
        assert_eq!(find_virtual_cable(&["Speakers".to_string()]), None);
        let vm = vec!["VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)".to_string()];
        assert!(find_virtual_cable(&vm).is_some());
    }

    use super::*;
    #[test]
    fn resampler_lengths_and_quality() {
        let mut r = Resampler::new(48000, 16000);
        let x: Vec<f32> = (0..48000).map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48000.0).sin() * 0.5).collect();
        let mut y = Vec::new();
        for c in x.chunks(480) {
            y.extend(r.process(c));
        }
        assert!((y.len() as i64 - 16000).abs() < 10, "len {}", y.len());
        let db = rms_db(&y[2000..]);
        assert!((db - rms_db(&x[6000..])).abs() < 0.5, "rms {db}");
        let mut up = Resampler::new(24000, 48000);
        let z = up.process(&vec![0.1; 2400]);
        assert!((z.len() as i64 - 4800).abs() < 5);
    }
    #[test]
    fn processor_chunks() {
        let got = Arc::new(Mutex::new(0usize));
        let g2 = got.clone();
        let mut p = InputProcessor::new(44100, 2, "mix", 0.0, Arc::new(move |c: AudioChunk| {
            assert_eq!(c.pcm.len(), CHUNK_SAMPLES * 2);
            *g2.lock().unwrap() += 1;
        }));
        p.push_interleaved(&vec![0.2; 44100 * 2]);
        assert!(*got.lock().unwrap() >= 9);
    }
    #[test]
    fn pcm_roundtrip() {
        let x = vec![0.0, 0.5, -0.5, 1.0];
        let y = pcm16_to_f32(&f32_to_pcm16(&x));
        assert!(x.iter().zip(&y).all(|(a, b)| (a - b).abs() < 1e-3));
    }
    fn tone(db: f32, secs: f32) -> Vec<f32> {
        let a = 10f32.powf(db / 20.0) * std::f32::consts::SQRT_2;
        (0..(16000.0 * secs) as usize).map(|i| a * (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / 16000.0).sin()).collect()
    }

    #[test]
    fn agc_lifts_quiet_and_tames_loud() {
        let mut agc = Agc::new(-18.0, 18.0);
        let mut q = tone(-34.0, 6.0);
        agc.process(&mut q);
        let tail = rms_db(&q[q.len() - 16000..]);
        assert!((tail + 18.0).abs() < 2.0, "quiet tail {tail}");
        let mut l = tone(-3.0, 2.0);
        agc.process(&mut l);
        assert!(l.iter().all(|v| v.abs() <= 1.0));
        let tail = rms_db(&l[l.len() - 8000..]);
        assert!(tail < -12.0, "loud tail {tail}");
    }

    #[test]
    fn agc_does_not_pump_silence_and_warns_once() {
        let mut agc = Agc::new(-18.0, 18.0);
        let mut noise: Vec<f32> = (0..32000).map(|i| ((i * 7919 % 1000) as f32 / 1000.0 - 0.5) * 0.0006).collect();
        assert!(!agc.process(&mut noise));
        assert!(agc.gain_db() < 1.0, "gain on noise {}", agc.gain_db());
        // мовлення з паузами: 300 мс голосу, 200 мс тиші
        let mut very_quiet: Vec<f32> = tone(-58.0, 12.0).iter().enumerate()
            .map(|(i, v)| if i % 8000 < 4800 { *v } else { 0.0 }).collect();
        let mut warned = 0;
        for c in very_quiet.chunks_mut(1600) { if agc.process(c) { warned += 1; } }
        assert_eq!(warned, 1);
    }

}
