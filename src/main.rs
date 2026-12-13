//! STRILA: синхронний переклад мовлення EN⇄UK через Gemini Live Translate.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use strila::{config, i18n, logging, ui};

use std::sync::Arc;

fn main() -> eframe::Result<()> {
    let settings = config::Settings::load();
    logging::init(settings.verbose_log);
    // гучності інших програм, якщо попередній запуск завершився під час приглушення
    strila::winmix::recover();
    i18n::set_lang(i18n::lang_from_code(&settings.ui_lang));
    let (w, h) = (settings.window_w, settings.window_h);
    let shared = ui::state::Shared::new(settings);
    // події контролера -> спільний стан (окремий потік)
    ui::state::spawn_pump(shared.clone(), shared.ctrl.take_rx());
    ui::state::spawn_pump_rev(shared.clone(), shared.ctrl_rev.take_rx());
    // автозапуск і автозупинка за таймером
    ui::state::spawn_timer(shared.clone());

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("{} · {} {} · {}", config::APP_NAME, config::APP_FULL_NAME, config::version_label(), config::build_id()))
            .with_inner_size([w, h])
            .with_min_inner_size([960.0, 640.0])
            .with_icon(Arc::new(ui::app_icon())),
        // три вікна (головне, субтитри, панель) малюються в одному потоці; з vsync кожне чекало б
        // на кадр монітора по черзі, і інтерфейс «підвисав». egui і так малює лише за потреби.
        vsync: false,
        ..Default::default()
    };
    let sh = shared.clone();
    eframe::run_native(config::APP_NAME, options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, sh)))))
}
