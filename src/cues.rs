//! Показ субтитрів блоками (pop-on): замість тексту, що «стрибає», на екрані стоїть цілий блок до двох
//! рядків, поки його встигнуть прочитати. Орієнтири зі стандартів субтитрування: до 42 знаків у рядку,
//! не більше двох рядків, близько 15 знаків на секунду, щонайменше ~1 с на блок.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct CueCfg {
    /// знаків у рядку
    pub line_chars: usize,
    /// рядків у блоці
    pub lines: usize,
    /// швидкість читання, знаків на секунду
    pub cps: f32,
    pub min_s: f32,
    pub max_s: f32,
    /// скільки тримати останній блок, коли нового немає
    pub hold_s: f32,
}

impl Default for CueCfg {
    fn default() -> Self {
        Self { line_chars: 42, lines: 2, cps: 15.0, min_s: 1.2, max_s: 7.0, hold_s: 8.0 }
    }
}

/// Розбивка фрази на рядки до `max` знаків; рядок переважно закінчується після розділового знака.
pub fn wrap(text: &str, max: usize) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    for (i, w) in words.iter().enumerate() {
        let len = cur.chars().count();
        let add = if cur.is_empty() { w.chars().count() } else { len + 1 + w.chars().count() };
        if add > max && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() { cur.push(' '); }
        cur.push_str(w);
        // природна межа: розділовий знак, а рядок уже заповнений більш ніж наполовину
        let punct = w.ends_with([',', ';', ':', '.', '!', '?', '…']);
        if punct && cur.chars().count() * 2 > max && i + 1 < words.len() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

/// Розбивка фрази на блоки по `lines` рядків.
pub fn to_cues(text: &str, cfg: &CueCfg) -> Vec<String> {
    let rows = wrap(text, cfg.line_chars.max(10));
    rows.chunks(cfg.lines.max(1)).map(|c| c.join("\n")).collect()
}

#[derive(Default)]
pub struct Pacer {
    queue: VecDeque<String>,
    current: Option<(String, Instant, Duration)>,
    /// незакінчене речення, що чекає продовження (щоб блок не рвався посеред думки)
    tail: String,
}

impl Pacer {
    fn dur(text: &str, cfg: &CueCfg) -> Duration {
        let n = text.chars().filter(|c| !c.is_whitespace()).count() as f32;
        Duration::from_secs_f32((n / cfg.cps.max(1.0)).clamp(cfg.min_s, cfg.max_s))
    }

    /// Готова фраза. Повні блоки йдуть у чергу, неповний залишок чекає продовження (до наступної фрази
    /// або `flush`), якщо фраза не закінчилась крапкою.
    pub fn push(&mut self, text: &str, cfg: &CueCfg) {
        let t = text.trim();
        if t.is_empty() { return; }
        let joined = if self.tail.is_empty() { t.to_string() } else { format!("{} {t}", self.tail) };
        self.tail.clear();
        let mut cues = to_cues(&joined, cfg);
        let ends = joined.ends_with(['.', '!', '?', '…']);
        let last_full = cues.last().map(|c| c.lines().count() >= cfg.lines.max(1)).unwrap_or(true);
        if !ends && !last_full {
            if let Some(last) = cues.pop() { self.tail = last.replace('\n', " "); }
        }
        self.queue.extend(cues);
    }

    /// Віддати залишок, що чекав продовження (пауза в мовленні).
    pub fn flush(&mut self, cfg: &CueCfg) {
        if !self.tail.is_empty() {
            let t = std::mem::take(&mut self.tail);
            self.queue.extend(to_cues(&t, cfg));
        }
    }

    pub fn clear(&mut self) {
        self.queue.clear();
        self.current = None;
        self.tail.clear();
    }

    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    /// Блок, який має бути на екрані зараз.
    pub fn tick(&mut self, now: Instant, cfg: &CueCfg) -> Option<String> {
        // незакінчене речення довго без продовження: показуємо як є
        let due = match &self.current {
            None => true,
            Some((_, shown, d)) => {
                // черга росте: показ пришвидшується, щоб не відставати від мовлення
                let k = match self.queue.len() { 0 | 1 => 1.0, 2 => 0.75, _ => 0.5 };
                now.duration_since(*shown) >= d.mul_f32(k).max(Duration::from_secs_f32(cfg.min_s * 0.6))
            }
        };
        if due {
            if let Some(next) = self.queue.pop_front() {
                let d = Self::dur(&next, cfg);
                self.current = Some((next, now, d));
            } else if let Some((_, shown, d)) = &self.current {
                if now.duration_since(*shown) > *d + Duration::from_secs_f32(cfg.hold_s) {
                    self.current = None;
                }
            }
        }
        self.current.as_ref().map(|c| c.0.clone())
    }

    pub fn has_tail(&self) -> bool {
        !self.tail.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_limit_and_after_punctuation() {
        let rows = wrap("Єдине, що мені хотілося ще раз повторити, це те, що більше стосується господарства.", 42);
        assert!(rows.iter().all(|r| r.chars().count() <= 42), "{rows:?}");
        assert!(rows[0].ends_with(','), "{rows:?}");
        assert_eq!(rows.join(" ").split_whitespace().count(), 13);
    }

    #[test]
    fn paces_blocks_by_reading_time() {
        let cfg = CueCfg::default();
        let mut p = Pacer::default();
        p.push("Перший блок тексту для читання.", &cfg);
        p.push("Другий блок.", &cfg);
        let t0 = Instant::now();
        assert_eq!(p.tick(t0, &cfg).as_deref(), Some("Перший блок тексту для читання."));
        // ще не прочитали: блок той самий
        assert_eq!(p.tick(t0 + Duration::from_millis(500), &cfg).as_deref(), Some("Перший блок тексту для читання."));
        assert_eq!(p.tick(t0 + Duration::from_secs(3), &cfg).as_deref(), Some("Другий блок."));
        // нового немає: тримаємо, потім прибираємо
        assert_eq!(p.tick(t0 + Duration::from_secs(5), &cfg).as_deref(), Some("Другий блок."));
        assert_eq!(p.tick(t0 + Duration::from_secs(30), &cfg), None);
    }

    #[test]
    fn unfinished_sentence_waits_for_continuation() {
        let cfg = CueCfg::default();
        let mut p = Pacer::default();
        p.push("вже приходить, знає", &cfg);
        assert_eq!(p.pending(), 0);
        assert!(p.has_tail());
        p.push("що це чиїсь дані.", &cfg);
        assert_eq!(p.pending(), 1);
        assert_eq!(p.tick(Instant::now(), &cfg).as_deref(), Some("вже приходить, знає що це чиїсь дані."));
        p.push("і далі", &cfg);
        p.flush(&cfg);
        assert_eq!(p.pending(), 1);
    }
}
