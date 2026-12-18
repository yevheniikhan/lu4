//! STRILA: ядро синхронного перекладу (спільне для програми з вікнами і strila-node без вікон).
pub mod audio;
pub mod catalog;
pub mod config;
pub mod cues;
pub mod controller;
pub mod costs;
pub mod dub;
pub mod langs;
pub mod review;
pub mod speak;
pub mod duplex;
pub mod gemini;
pub mod genai;
pub mod i18n;
pub mod livetx;
pub mod logging;
pub mod meeting;
pub mod media;
pub mod mqtt;
pub mod net;
pub mod refine;
pub mod report;
pub mod stems;
pub mod schedule;
pub mod secrets;
pub mod tools;
pub mod transcribe;
pub mod transcript;
pub mod update;
pub mod voicefx;
pub mod vtx;
#[cfg(test)]
mod testutil;
pub mod whisper;
pub mod winmix;
#[cfg(feature = "gui")]
pub mod ui;
