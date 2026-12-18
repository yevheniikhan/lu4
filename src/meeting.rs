//! Запис наради без перекладу: співрозмовники (звук ПК, крім STRILA, або loopback) і мій мікрофон
//! пишуться в окремі канали одного файлу. Лівий канал: співрозмовники, правий: я.
//! Після зупинки файл можна одразу транскрибувати (Gemini або локальний Whisper) і підсумувати.

use crate::audio::{self, AudioChunk, ChunkSink, WavRecorder};
use crate::config::{Settings, DEV_SAME};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const RATE: u32 = 16_000;
/// дірку в потоці (наприклад, пауза WASAPI) довшу за 0,1 с заповнюємо тишею, щоб канали не розходились
const GAP: u64 = RATE as u64 / 10;

/// Одна доріжка: WAV і лічильник записаних семплів на спільній шкалі часу.
struct Track {
    /// None: лише живі субтитри, звук не зберігається
    wav: Option<WavRecorder>,
    written: AtomicU64,
    level: Mutex<f32>,
    t0: Instant,
    /// канал для живого розпізнавання: 0 співрозмовники, 1 я
    ch: usize,
    live: Option<Arc<dyn crate::livetx::Feeder>>,
}

impl Track {
    #[cfg(test)]
    fn new(path: &Path, t0: Instant) -> Result<Arc<Self>, String> {
        Self::with_live(Some(path), t0, 0, None)
    }

    fn with_live(path: Option<&Path>, t0: Instant, ch: usize, live: Option<Arc<dyn crate::livetx::Feeder>>) -> Result<Arc<Self>, String> {
        let wav = match path { Some(p) => Some(WavRecorder::create(p, RATE)?), None => None };
        Ok(Arc::new(Self { wav, written: AtomicU64::new(0), level: Mutex::new(-90.0), t0, ch, live }))
    }

    fn close(&self) {
        if let Some(w) = &self.wav { w.close(); }
    }

    fn push(&self, c: &AudioChunk) {
        let n = (c.pcm.len() / 2) as u64;
        let end = (c.t.saturating_duration_since(self.t0).as_secs_f64() * RATE as f64) as u64;
        let start = end.saturating_sub(n);
        let w = self.written.load(Ordering::Relaxed);
        if let Some(wav) = &self.wav {
            if start > w + GAP {
                pad(wav, start - w);
                self.written.store(start, Ordering::Relaxed);
            }
            wav.write(&c.pcm);
        }
        self.written.fetch_add(n, Ordering::Relaxed);
        *self.level.lock().unwrap() = c.level_db;
        if let Some(l) = &self.live {
            l.feed(self.ch, c);
        }
    }

    fn sink(self: &Arc<Self>) -> ChunkSink {
        let me = self.clone();
        Arc::new(move |c: AudioChunk| me.push(&c))
    }
}

fn pad(wav: &WavRecorder, samples: u64) {
    let zeros = vec![0u8; 3200];
    let mut left = samples * 2;
    while left > 0 {
        let k = left.min(zeros.len() as u64) as usize;
        wav.write(&zeros[..k]);
        left -= k as u64;
    }
}

enum Capture {
    Stream(#[allow(dead_code)] audio::AudioStream),
    System(#[allow(dead_code)] crate::winmix::SystemCapture),
}

pub struct Recorder {
    pub folder: PathBuf,
    pub started: Instant,
    pub others_name: String,
    pub mic_name: String,
    others: Arc<Track>,
    me: Arc<Track>,
    /// потоки захоплення живуть в окремому потоці (cpal::Stream не можна передавати між потоками)
    stop_tx: std::sync::mpsc::Sender<()>,
    worker: Option<std::thread::JoinHandle<()>>,
    live: Option<Arc<dyn crate::livetx::Feeder>>,
}

/// Тека нової наради: <тека записів>/Meetings/РРРР-ММ-ДД_ГГ-ХХ.
pub fn new_folder(root: &Path) -> PathBuf {
    let base = root.join("Meetings").join(chrono::Local::now().format("%Y-%m-%d_%H-%M").to_string());
    let mut p = base.clone();
    let mut i = 2;
    while p.exists() {
        p = PathBuf::from(format!("{}_{i}", base.display()));
        i += 1;
    }
    p
}

impl Recorder {
    /// `folder` і `t0` задає той, хто запускає й живе розпізнавання, щоб час реплік збігався з записом.
    pub fn start(s: &Settings, folder: PathBuf, t0: Instant, live: Option<Arc<dyn crate::livetx::Feeder>>) -> Result<Self, String> {
        Self::start_with(s, folder, t0, live, [true, true], true, 0.0)
    }

    /// `channels`: які канали йдуть у живе розпізнавання (0 співрозмовники, 1 я);
    /// `keep_audio = false`: лише субтитри, звук не пишеться на диск.
    pub fn start_with(s: &Settings, folder: PathBuf, t0: Instant, live: Option<Arc<dyn crate::livetx::Feeder>>,
                      channels: [bool; 2], keep_audio: bool, gain_db: f32) -> Result<Self, String> {
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let (po, pm) = (folder.join("others.wav"), folder.join("me.wav"));
        let others = Track::with_live(keep_audio.then_some(po.as_path()), t0, 0, live.clone().filter(|_| channels[0]))?;
        let me = Track::with_live(keep_audio.then_some(pm.as_path()), t0, 1, live.clone().filter(|_| channels[1]))?;
        let (src, dev) = (s.meet_source.clone(), s.meet_device.clone());
        let mic = if s.meet_mic == DEV_SAME { s.input_device.clone() } else { s.meet_mic.clone() };
        let (so, sm) = (others.sink(), me.sink());
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(String, String), String>>();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::Builder::new().name("meeting".into()).spawn(move || {
            let started = (|| {
                let (cap, on) = match src.as_str() {
                    "system" => crate::winmix::start("mix", gain_db, so, None).map(|(c, n)| (Capture::System(c), n))?,
                    "device" => audio::start_input(&dev, false, "mix", gain_db, so, None).map(|(c, n)| (Capture::Stream(c), n))?,
                    _ => audio::start_input(&dev, true, "mix", gain_db, so, None).map(|(c, n)| (Capture::Stream(c), n))?,
                };
                let (st, mn) = audio::start_input(&mic, false, "mix", 0.0, sm, None)?;
                Ok::<_, String>((vec![cap, Capture::Stream(st)], on, mn))
            })();
            match started {
                Ok((caps, on, mn)) => {
                    let _ = ready_tx.send(Ok((on, mn)));
                    let _ = stop_rx.recv();
                    drop(caps);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        }).map_err(|e| e.to_string())?;
        let (others_name, mic_name) = match ready_rx.recv().map_err(|e| e.to_string())? {
            Ok(x) => x,
            Err(e) => {
                let _ = worker.join();
                others.close();
                me.close();
                if keep_audio { let _ = std::fs::remove_dir_all(&folder); }
                return Err(e);
            }
        };
        log::info!("meeting: {} ← {others_name} + {mic_name}", folder.display());
        Ok(Self { folder, started: t0, others_name, mic_name, others, me, stop_tx, worker: Some(worker), live })
    }

    pub fn elapsed(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// Рівні (дБ): співрозмовники, я.
    pub fn levels(&self) -> (f32, f32) {
        (*self.others.level.lock().unwrap(), *self.me.level.lock().unwrap())
    }

    /// Зупиняє запис і зводить доріжки в один стереофайл. Повертає шлях до нього.
    pub fn stop(mut self) -> Result<PathBuf, String> {
        let _ = self.stop_tx.send(());
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        if let Some(l) = self.live.take() {
            l.finish();
        }
        let (Some(ow), Some(mw)) = (&self.others.wav, &self.me.wav) else {
            // лише субтитри: звуку немає, лишаються текстові файли в теці
            return Ok(self.folder.clone());
        };
        // вирівнюємо довжини, щоб канали закінчувались разом
        let (a, b) = (self.others.written.load(Ordering::Relaxed), self.me.written.load(Ordering::Relaxed));
        let len = a.max(b);
        pad(ow, len - a);
        pad(mw, len - b);
        ow.close();
        mw.close();
        let (l, r) = (self.folder.join("others.wav"), self.me_path());
        let out = combine(&l, &r, &self.folder)?;
        let _ = std::fs::remove_file(&l);
        let _ = std::fs::remove_file(&r);
        Ok(out)
    }

    fn me_path(&self) -> PathBuf {
        self.folder.join("me.wav")
    }
}

/// Два моно-WAV → стерео: з ffmpeg у стислий Opus (meeting.ogg), без нього у WAV (meeting.wav).
pub fn combine(left: &Path, right: &Path, folder: &Path) -> Result<PathBuf, String> {
    if let Some(ff) = crate::tools::find(crate::tools::Tool::Ffmpeg) {
        let out = folder.join("meeting.ogg");
        let r = crate::tools::command(&ff)
            .args(["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-i"]).arg(left).arg("-i").arg(right)
            .args(["-filter_complex", "[0:a][1:a]amerge=inputs=2[a]", "-map", "[a]", "-c:a", "libopus", "-b:a", "48k"])
            .arg(&out)
            .output();
        if matches!(&r, Ok(o) if o.status.success()) && out.is_file() {
            return Ok(out);
        }
        log::warn!("meeting: ffmpeg merge failed, writing WAV");
    }
    let out = folder.join("meeting.wav");
    interleave(left, right, &out)?;
    Ok(out)
}

pub fn interleave(left: &Path, right: &Path, out: &Path) -> Result<(), String> {
    let mut a = hound::WavReader::open(left).map_err(|e| e.to_string())?;
    let mut b = hound::WavReader::open(right).map_err(|e| e.to_string())?;
    let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(out, spec).map_err(|e| e.to_string())?;
    let mut ia = a.samples::<i16>();
    let mut ib = b.samples::<i16>();
    loop {
        let (x, y) = (ia.next(), ib.next());
        if x.is_none() && y.is_none() {
            break;
        }
        w.write_sample(x.and_then(Result::ok).unwrap_or(0)).map_err(|e| e.to_string())?;
        w.write_sample(y.and_then(Result::ok).unwrap_or(0)).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(samples: usize, at: Instant) -> AudioChunk {
        AudioChunk { pcm: vec![1u8; samples * 2], level_db: -20.0, t: at }
    }

    #[test]
    fn gaps_are_filled_so_channels_stay_aligned() {
        let dir = std::env::temp_dir().join(format!("strila_meet_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t0 = Instant::now();
        let tr = Track::new(&dir.join("a.wav"), t0).unwrap();
        let sec = std::time::Duration::from_secs(1);
        tr.push(&chunk(16000, t0 + sec));     // 0..1 с
        tr.push(&chunk(16000, t0 + sec * 3)); // пропуск 1..2 с заповнюється тишею
        tr.push(&chunk(16000, t0 + sec * 4)); // без пропуску
        assert_eq!(tr.written.load(Ordering::Relaxed), 64000);
        tr.close();
        let r = hound::WavReader::open(dir.join("a.wav")).unwrap();
        assert_eq!(r.len(), 64000);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn interleave_pads_shorter_channel() {
        let dir = std::env::temp_dir().join(format!("strila_meet_i_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        for (name, n, v) in [("l.wav", 4, 100i16), ("r.wav", 2, -100)] {
            let mut w = hound::WavWriter::create(dir.join(name), spec).unwrap();
            for _ in 0..n { w.write_sample(v).unwrap(); }
            w.finalize().unwrap();
        }
        interleave(&dir.join("l.wav"), &dir.join("r.wav"), &dir.join("s.wav")).unwrap();
        let mut r = hound::WavReader::open(dir.join("s.wav")).unwrap();
        assert_eq!(r.spec().channels, 2);
        let s: Vec<i16> = r.samples::<i16>().map(Result::unwrap).collect();
        assert_eq!(s, [100, -100, 100, -100, 100, 0, 100, 0]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn folders_do_not_collide() {
        let root = std::env::temp_dir().join(format!("strila_meet_f_{}", std::process::id()));
        let a = new_folder(&root);
        std::fs::create_dir_all(&a).unwrap();
        let b = new_folder(&root);
        assert_ne!(a, b);
        let _ = std::fs::remove_dir_all(root);
    }
}

/// Наскрізна перевірка з PulseAudio: STRILA_PULSE_TEST=1 cargo test meeting_pulse -- --nocapture
/// (потрібні приймачі strila_test і strila_mic; у перший грає «співрозмовник», у другий «я»).
#[cfg(test)]
mod pulse {
    #[test]
    fn meeting_pulse() {
        if std::env::var("STRILA_PULSE_TEST").is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("strila_meet_pulse_{}", std::process::id()));
        let mut s = crate::config::Settings::default();
        s.output_dir = dir.display().to_string();
        s.meet_source = "device".into();
        s.meet_device = "pulse:strila_test.monitor".into();
        s.meet_mic = "pulse:strila_mic.monitor".into();
        let folder = super::new_folder(std::path::Path::new(&s.output_dir));
        let r = super::Recorder::start(&s, folder, std::time::Instant::now(), None).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(6));
        let lv = r.levels();
        let out = r.stop().unwrap();
        println!("levels {lv:?} → {}", out.display());
        assert!(out.is_file());
    }
}
