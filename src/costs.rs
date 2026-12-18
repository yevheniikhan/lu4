//! Лічильник додаткових витрат поза сесією перекладу: живе розпізнавання (субтитри, окремий оригінал),
//! рецензент субтитрів, озвучення написаного. Ціни з каталогу моделей (за 1 млн токенів або за хвилину).

use std::sync::Mutex;

static TOTAL: Mutex<f64> = Mutex::new(0.0);

/// Додати витрату, USD.
pub fn add(usd: f64) {
    if usd.is_finite() && usd > 0.0 {
        *TOTAL.lock().unwrap() += usd;
    }
}

/// Усього з запуску програми, USD.
pub fn total() -> f64 {
    *TOTAL.lock().unwrap()
}

/// Ціна хвилини живого розпізнавання (якщо в каталозі немає, звична ціна Transcribe Live).
pub fn live_per_min(model: &str) -> f64 {
    crate::catalog::per_min(model).unwrap_or(0.009)
}

/// Вартість запиту за токенами.
pub fn tokens(model: &str, tin: u64, tout: u64) -> f64 {
    crate::catalog::price(model).map(|((pi, po), _, _)| (tin as f64 * pi + tout as f64 * po) / 1e6).unwrap_or(0.0)
}

/// Озвучення: аудіо рахується як 32 токени на секунду звуку.
pub fn tts(model: &str, text_chars: usize, audio_s: f64) -> f64 {
    tokens(model, (text_chars / 4) as u64, (audio_s * 32.0) as u64)
}

#[cfg(test)]
mod tests {
    #[test]
    fn adds_and_prices() {
        let before = super::total();
        super::add(0.5);
        super::add(f64::NAN);
        super::add(-1.0);
        assert!((super::total() - before - 0.5).abs() < 1e-9);
        assert!(super::live_per_min("unknown-model") > 0.0);
    }
}
