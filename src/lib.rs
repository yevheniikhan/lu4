//! STRILA: ядро синхронного перекладу (спільне для програми з вікнами і strila-node без вікон).
pub mod audio;
pub mod config;
pub mod controller;
pub mod gemini;
pub mod i18n;
pub mod logging;
pub mod secrets;
pub mod transcript;
#[cfg(feature = "gui")]
pub mod ui;
