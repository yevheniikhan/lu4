//! Режим «Звук ПК, крім STRILA»: один звуковий вихід для оригіналу й перекладу.
//!
//! 1. Запис: Windows process loopback у режимі виключення (PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE)
//!    для процесу STRILA. Записується все, що грають інші програми, але не голос перекладу, тож переклад
//!    не потрапляє назад у розпізнавання. Потрібні Windows 11 або Windows 10 2004 і новіші.
//! 2. Приглушення: гучність сесій інших програм у мікшері Windows (ISimpleAudioVolume) зменшується, поки
//!    звучить переклад (або постійно). Process loopback записує звук уже після гучності сесії, тому запис
//!    підсилюється рівно на обернену величину: розпізнавання отримує оригінал на повному рівні.
//! 3. Безпека: початкові гучності записуються в журнал. Після збою чи аварійного завершення STRILA
//!    під час наступного запуску повертає гучності, яких користувач сам не змінював.
use crate::audio::{ChunkSink, Player};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

/// Найменша гучність оригіналу під час приглушення: нуль не можна компенсувати при записі.
pub const MIN_DUCK: f32 = 0.05;
/// Крок плавної зміни гучності за один такт (40 мс): повне приглушення до 0,3 триває ~0,25 с.
const STEP: f32 = 0.12;

/// Спільний стан приглушення: ціль задає контролер, поточне значення веде потік приглушення,
/// а потік запису ділить на нього звук.
#[derive(Default)]
pub struct Duck {
    target: AtomicU32,
    applied: AtomicU32,
    auto: std::sync::Mutex<Option<Auto>>,
    /// програми, гучністю яких зараз керує STRILA (для мікшера й журналу)
    pub programs: std::sync::Mutex<Vec<String>>,
}

/// Автоматична ціль: стежимо за рівнем голосу перекладу.
#[cfg_attr(not(windows), allow(dead_code))]
struct Auto {
    outs: Vec<Player>,
    mode: String,
    level: f32,
    paused: Arc<AtomicBool>,
    last_voice: std::time::Instant,
}

/// Поріг, вище якого голос перекладу вважається таким, що звучить, і утримання після нього.
#[cfg_attr(not(windows), allow(dead_code))]
const VOICE_DB: f32 = -45.0;
const HOLD: std::time::Duration = std::time::Duration::from_millis(1200);

impl Duck {
    pub fn new() -> Arc<Self> {
        let d = Self::default();
        d.target.store(1.0f32.to_bits(), Ordering::Relaxed);
        d.applied.store(1.0f32.to_bits(), Ordering::Relaxed);
        let d = Arc::new(d);
        *CURRENT.lock().unwrap() = Arc::downgrade(&d);
        d
    }
    pub fn set_target(&self, v: f32) {
        self.target.store(v.clamp(MIN_DUCK, 1.0).to_bits(), Ordering::Relaxed);
    }
    pub fn target(&self) -> f32 {
        f32::from_bits(self.target.load(Ordering::Relaxed))
    }
    pub fn applied(&self) -> f32 {
        f32::from_bits(self.applied.load(Ordering::Relaxed))
    }
    #[cfg_attr(not(windows), allow(dead_code))]
    fn set_applied(&self, v: f32) {
        self.applied.store(v.to_bits(), Ordering::Relaxed);
    }
    /// Ціль за режимом і рівнем голосу перекладу (`out`), перевіряється в потоці приглушення кожні 40 мс.
    /// `outs`: виходи, де звучить переклад (навушники, віртуальний мікрофон, контроль).
    pub fn follow(&self, outs: Vec<Player>, mode: &str, level: f32, paused: Arc<AtomicBool>) {
        let last_voice = std::time::Instant::now() - HOLD * 2;
        *self.auto.lock().unwrap() = Some(Auto { outs, mode: mode.to_string(), level, paused, last_voice });
    }
    #[cfg_attr(not(windows), allow(dead_code))]
    /// Нова гучність інших програм під час перекладу (з мікшера, без перезапуску).
    pub fn set_level(&self, level: f32) {
        if let Some(a) = self.auto.lock().unwrap().as_mut() {
            a.level = level.clamp(MIN_DUCK, 1.0);
        }
    }
    #[cfg_attr(not(windows), allow(dead_code))]
    fn update_target(&self) {
        let mut g = self.auto.lock().unwrap();
        if let Some(a) = g.as_mut() {
            if a.outs.iter().any(|o| o.level_db() > VOICE_DB) {
                a.last_voice = std::time::Instant::now();
            }
            let sounding = a.last_voice.elapsed() < HOLD && !a.paused.load(Ordering::Relaxed);
            let t = duck_target(&a.mode, a.level, sounding);
            drop(g);
            self.set_target(t);
        }
    }
    /// Множник для запису, що знімає приглушення.
    pub fn compensation(&self) -> f32 {
        1.0 / self.applied().max(MIN_DUCK)
    }
}

static CURRENT: std::sync::Mutex<std::sync::Weak<Duck>> = std::sync::Mutex::new(std::sync::Weak::new());

/// Приглушення поточної сесії (для мікшера): програми й поточна гучність.
pub fn current() -> Option<(Vec<String>, f32)> {
    CURRENT.lock().unwrap().upgrade().map(|d| (d.programs.lock().unwrap().clone(), d.applied()))
}

/// Один крок плавної зміни до цілі.
pub fn ramp(current: f32, target: f32) -> f32 {
    if (target - current).abs() <= STEP { target } else if target > current { current + STEP } else { current - STEP }
}

/// Ціль приглушення для режиму: "off", "always" або "speech" (лише поки звучить переклад).
pub fn duck_target(mode: &str, level: f32, translation_sounding: bool) -> f32 {
    match mode {
        "always" => level,
        "speech" if translation_sounding => level,
        _ => 1.0,
    }
}

/// Запис журналу: сесія іншої програми та її гучність до приглушення.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub id: String,
    pub pid: u32,
    pub orig: f32,
}

fn journal_path() -> std::path::PathBuf {
    crate::config::app_dir().join("ducked.json")
}

fn save_journal(e: &[Entry]) {
    let p = journal_path();
    if e.is_empty() {
        let _ = std::fs::remove_file(p);
    } else if let Ok(t) = serde_json::to_string(e) {
        let _ = std::fs::write(p, t);
    }
}

fn load_journal() -> Vec<Entry> {
    std::fs::read_to_string(journal_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Чи повертати гучність після збою: лише якщо сесія досі тихіша за початкову в межах нашого приглушення.
/// Якщо користувач сам зробив її гучнішою або ще тихішою, не чіпаємо.
pub fn should_restore(current: f32, orig: f32) -> bool {
    current < orig - 0.005 && current >= orig * MIN_DUCK - 0.02
}

/// Поточна гучність сесії, якої не змінювали ми, стає новою «початковою».
pub fn adopt_user_change(current: f32, last_set: f32, applied: f32, orig: f32) -> f32 {
    if (current - last_set).abs() > 0.02 { (current / applied.max(MIN_DUCK)).min(1.0) } else { orig }
}

/// Запис звуку ПК без STRILA.
pub struct SystemCapture {
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Drop for SystemCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// Запускає запис і, якщо `duck` задано, потік приглушення інших програм.
pub fn start(channel_mode: &str, gain_db: f32, sink: ChunkSink, duck: Option<Arc<Duck>>) -> Result<(SystemCapture, String), String> {
    imp::start(channel_mode, gain_db, sink, duck)
}

/// Перевірка без перекладу: на `secs` секунд приглушує всі інші програми до `level` і повертає їхні назви.
pub fn test_duck(level: f32, secs: f32) -> Result<Vec<String>, String> {
    imp::test_duck(level, secs)
}

/// Повернення гучностей після аварійного завершення попереднього запуску (виклик під час старту програми).
pub fn recover() {
    let j = load_journal();
    if j.is_empty() {
        return;
    }
    let n = imp::restore(&j);
    log::info!("Після попереднього запуску повернуто гучність {n} з {} сесій інших програм", j.len());
    save_journal(&[]);
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn start(_: &str, _: f32, _: ChunkSink, _: Option<Arc<Duck>>) -> Result<(SystemCapture, String), String> {
        Err(crate::i18n::t("sys.windows_only").into())
    }
    pub fn restore(_: &[Entry]) -> usize {
        0
    }
    pub fn test_duck(_: f32, _: f32) -> Result<Vec<String>, String> {
        Err(crate::i18n::t("sys.windows_only").into())
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::audio::InputProcessor;
    use std::collections::{HashMap, VecDeque};
    use std::time::{Duration, Instant};
    use windows::core::Interface;
    use windows::Win32::Media::Audio::{
        eRender, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

    /// Назва програми за pid (chrome.exe, Zoom.exe); для системних звуків і недоступних процесів — pid.
    fn proc_name(pid: u32) -> String {
        if pid == 0 {
            return "system sounds".into();
        }
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return format!("pid {pid}") };
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len);
            let _ = CloseHandle(h);
            if r.is_err() {
                return format!("pid {pid}");
            }
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string()
        }
    }

    fn names(pids: impl Iterator<Item = u32>) -> Vec<String> {
        let mut v: Vec<String> = pids.map(proc_name).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn test_duck(level: f32, secs: f32) -> Result<Vec<String>, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let list = sessions().map_err(|e| e.to_string())?;
        let mut done = Vec::new();
        for (_, pid, vol) in &list {
            if let Some(cur) = get(vol) {
                set(vol, cur * level.clamp(MIN_DUCK, 1.0));
                done.push((vol.clone(), cur, *pid));
            }
        }
        log::info!("Перевірка приглушення: {} сесій, рівень {:.0}%", done.len(), level * 100.0);
        std::thread::sleep(Duration::from_secs_f32(secs.clamp(0.5, 10.0)));
        for (vol, orig, _) in &done {
            set(vol, *orig);
        }
        Ok(names(done.iter().map(|d| d.2)))
    }

    const RATE: usize = 48_000;
    const CH: usize = 2;

    pub fn start(channel_mode: &str, gain_db: f32, sink: ChunkSink, duck: Option<Arc<Duck>>) -> Result<(SystemCapture, String), String> {
        let stop = Arc::new(AtomicBool::new(false));
        let comp = duck.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let (s1, mode) = (stop.clone(), channel_mode.to_string());
        let cap = std::thread::Builder::new().name("system-capture".into()).spawn(move || {
            if let Err(e) = capture_loop(&s1, &mode, gain_db, sink, comp, &ready_tx) {
                let _ = ready_tx.send(Err(e.clone()));
                log::error!("Запис звуку ПК: {e}");
            }
        }).map_err(|e| e.to_string())?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                stop.store(true, Ordering::Relaxed);
                let _ = cap.join();
                return Err(format!("{}: {e}", crate::i18n::t("sys.capture_failed")));
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                return Err(crate::i18n::t("sys.capture_failed").into());
            }
        }
        let mut threads = vec![cap];
        if let Some(d) = duck {
            let s2 = stop.clone();
            threads.push(std::thread::Builder::new().name("ducker".into()).spawn(move || duck_loop(&s2, &d)).map_err(|e| e.to_string())?);
        }
        Ok((SystemCapture { stop, threads }, crate::i18n::t("aud.k_system").to_string()))
    }

    fn capture_loop(stop: &AtomicBool, mode: &str, gain_db: f32, sink: ChunkSink, duck: Option<Arc<Duck>>,
                    ready: &std::sync::mpsc::Sender<Result<(), String>>) -> Result<(), String> {
        let _ = wasapi::initialize_mta();
        let fmt = wasapi::WaveFormat::new(32, 32, wasapi::SampleType::Float, RATE, CH, None);
        let block = fmt.get_blockalign() as usize;
        let mut client = wasapi::AudioClient::new_application_loopback_client(std::process::id(), false)
            .map_err(|e| e.to_string())?;
        let stream_mode = wasapi::StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 200_000 };
        client.initialize_client(&fmt, wasapi::Direction::Capture, stream_mode, None).map_err(|e| e.to_string())?;
        let event = client.set_get_eventhandle().map_err(|e| e.to_string())?;
        let capture = client.get_audiocaptureclient().map_err(|e| e.to_string())?;
        client.start_stream().map_err(|e| e.to_string())?;
        log::info!("Запис звуку ПК без STRILA: process loopback, {RATE} Гц, {CH} кан.");
        let _ = ready.send(Ok(()));
        let mut proc_ = InputProcessor::new(RATE as u32, CH, mode, gain_db, sink);
        let mut bytes: VecDeque<u8> = VecDeque::new();
        let mut last_data = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let _ = event.wait_for_event(100);
            loop {
                match capture.get_next_packet_size() {
                    Ok(Some(n)) if n > 0 => {
                        capture.read_from_device_to_deque(&mut bytes).map_err(|e| e.to_string())?;
                    }
                    Ok(_) => break,
                    Err(e) => return Err(e.to_string()),
                }
            }
            let frames = bytes.len() / block;
            if frames > 0 {
                let k = duck.as_ref().map(|d| d.compensation()).unwrap_or(1.0);
                let mut x = Vec::with_capacity(frames * CH);
                let raw: Vec<u8> = bytes.drain(..frames * block).collect();
                for s in raw.chunks_exact(4) {
                    x.push((f32::from_le_bytes([s[0], s[1], s[2], s[3]]) * k).clamp(-1.0, 1.0));
                }
                proc_.push_interleaved(&x);
                last_data = Instant::now();
            } else if last_data.elapsed() >= Duration::from_millis(100) {
                // коли ніхто нічого не грає, Windows не надсилає пакетів: додаємо тишу, щоб час ішов рівно
                let n = (RATE as f64 * last_data.elapsed().as_secs_f64()) as usize;
                proc_.push_interleaved(&vec![0.0; n.min(RATE) * CH]);
                last_data = Instant::now();
            }
        }
        let _ = client.stop_stream();
        Ok(())
    }

    struct Tracked {
        vol: ISimpleAudioVolume,
        pid: u32,
        orig: f32,
        last_set: f32,
    }

    /// Сесії всіх активних пристроїв виводу, крім власних: (ідентифікатор, pid, гучність).
    fn sessions() -> windows::core::Result<Vec<(String, u32, ISimpleAudioVolume)>> {
        let own = std::process::id();
        let mut out = Vec::new();
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let coll = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for i in 0..coll.GetCount()? {
                let Ok(dev) = coll.Item(i) else { continue };
                let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let Ok(se) = mgr.GetSessionEnumerator() else { continue };
                for j in 0..se.GetCount().unwrap_or(0) {
                    let Ok(ctl) = se.GetSession(j) else { continue };
                    if ctl.GetState().map(|s| s == AudioSessionStateExpired).unwrap_or(true) {
                        continue;
                    }
                    let Ok(c2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                    let pid = c2.GetProcessId().unwrap_or(0);
                    if pid == own {
                        continue;
                    }
                    let id = match c2.GetSessionInstanceIdentifier() {
                        Ok(p) => {
                            let s = p.to_string().unwrap_or_default();
                            CoTaskMemFree(Some(p.0 as *const _));
                            s
                        }
                        Err(_) => continue,
                    };
                    if let Ok(v) = ctl.cast::<ISimpleAudioVolume>() {
                        out.push((id, pid, v));
                    }
                }
            }
        }
        Ok(out)
    }

    fn get(v: &ISimpleAudioVolume) -> Option<f32> {
        unsafe { v.GetMasterVolume().ok() }
    }

    fn set(v: &ISimpleAudioVolume, x: f32) {
        unsafe {
            let _ = v.SetMasterVolume(x.clamp(0.0, 1.0), std::ptr::null());
        }
    }

    fn duck_loop(stop: &AtomicBool, duck: &Duck) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut tracked: HashMap<String, Tracked> = HashMap::new();
        let mut last_scan = Instant::now() - Duration::from_secs(10);
        let mut written = 1.0f32;
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(40));
            duck.update_target();
            let applied = ramp(duck.applied(), duck.target());
            duck.set_applied(applied);
            let mut changed = false;
            if last_scan.elapsed() >= Duration::from_secs(1) {
                last_scan = Instant::now();
                if let Ok(list) = sessions() {
                    let live: std::collections::HashSet<String> = list.iter().map(|(id, _, _)| id.clone()).collect();
                    let before = tracked.len();
                    tracked.retain(|id, _| live.contains(id));
                    changed |= tracked.len() != before;
                    for (id, pid, vol) in list {
                        if let Some(t) = tracked.get_mut(&id) {
                            if let Some(cur) = get(&t.vol) {
                                t.orig = adopt_user_change(cur, t.last_set, applied, t.orig);
                            }
                        } else if let Some(cur) = get(&vol) {
                            tracked.insert(id.clone(), Tracked { vol, pid, orig: cur, last_set: cur });
                            changed = true;
                            written = -1.0; // нову сесію одразу приводимо до поточного рівня
                        }
                    }
                }
                if changed {
                    let n = names(tracked.values().map(|t| t.pid));
                    log::info!("Приглушення: {} сесій ({})", tracked.len(), n.join(", "));
                    *duck.programs.lock().unwrap() = n;
                    save_journal(&tracked.iter().map(|(id, t)| Entry { id: id.clone(), pid: t.pid, orig: t.orig }).collect::<Vec<_>>());
                }
            }
            if (applied - written).abs() > 0.002 {
                for t in tracked.values_mut() {
                    t.last_set = t.orig * applied;
                    set(&t.vol, t.last_set);
                }
                if (applied - 1.0).abs() < 1e-3 || (applied - duck.target()).abs() < 1e-3 {
                    log::debug!("Інші програми: {:.0}% ({} сесій)", applied * 100.0, tracked.len());
                }
                written = applied;
            }
        }
        // повернення: лише ті сесії, гучність яких досі наша
        for t in tracked.values() {
            if get(&t.vol).map(|c| (c - t.last_set).abs() <= 0.02).unwrap_or(false) {
                set(&t.vol, t.orig);
            }
        }
        duck.set_applied(1.0);
        save_journal(&[]);
    }

    pub fn restore(j: &[Entry]) -> usize {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let Ok(list) = sessions() else { return 0 };
        let mut n = 0;
        for (id, _, vol) in list {
            if let Some(e) = j.iter().find(|e| e.id == id) {
                if get(&vol).map(|c| should_restore(c, e.orig)).unwrap_or(false) {
                    set(&vol, e.orig);
                    n += 1;
                }
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramps_smoothly_and_stops_at_target() {
        let mut v = 1.0;
        let mut steps = 0;
        while (v - 0.3f32).abs() > 1e-6 {
            v = ramp(v, 0.3);
            steps += 1;
        }
        assert_eq!(steps, 6, "~0,25 с при такті 40 мс");
        assert_eq!(ramp(0.95, 1.0), 1.0);
    }

    #[test]
    fn targets_by_mode() {
        assert_eq!(duck_target("off", 0.3, true), 1.0);
        assert_eq!(duck_target("always", 0.3, false), 0.3);
        assert_eq!(duck_target("speech", 0.3, false), 1.0);
        assert_eq!(duck_target("speech", 0.3, true), 0.3);
    }

    #[test]
    fn compensation_undoes_ducking_and_never_divides_by_zero() {
        let d = Duck::new();
        assert_eq!(d.compensation(), 1.0);
        d.set_applied(0.25);
        assert!((d.compensation() - 4.0).abs() < 1e-6);
        d.set_target(0.0);
        assert_eq!(d.target(), MIN_DUCK);
        d.set_applied(0.0);
        assert!((d.compensation() - 20.0).abs() < 1e-6);
    }

    #[test]
    fn restores_only_untouched_sessions() {
        assert!(should_restore(0.24, 0.8), "наше приглушення 0,3 від 0,8");
        assert!(!should_restore(0.8, 0.8), "вже повернуто");
        assert!(!should_restore(0.9, 0.8), "користувач зробив гучніше");
        assert!(!should_restore(0.0, 0.8), "користувач вимкнув звук сам");
    }

    #[test]
    fn user_volume_change_becomes_new_original() {
        // ми поставили 0,3 (приглушення 0,3 від початкових 1,0), користувач змінив гучність сам
        assert!((adopt_user_change(0.45, 0.3, 0.3, 1.0) - 1.0).abs() < 1e-6, "0,45/0,3 обрізається до 1,0");
        assert!((adopt_user_change(0.12, 0.3, 0.3, 1.0) - 0.4).abs() < 1e-6);
        assert_eq!(adopt_user_change(0.3, 0.3, 0.3, 1.0), 1.0, "нічого не змінено");
    }
}
