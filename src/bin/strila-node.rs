//! strila-node: рушій перекладу STRILA без вікон для вузлів-перекладачів (Docker, сервер).
//!
//! Керування рядками JSON через stdin, події рядками JSON у stdout. Секрети приходять лише в команді
//! `start` і живуть тільки в пам'яті процесу: на диск і в журнал вони не потрапляють.
//!
//! Команди (stdin):
//!   {"cmd":"start","settings":{...частина Settings...},"secrets":{"gemini_api_key":"..."}}
//!   {"cmd":"stop"}  {"cmd":"pause","on":true}  {"cmd":"voice","on":false}  {"cmd":"quit"}
//! Події (stdout):
//!   ready, status, log, line, partial, levels, metrics, state, error
use strila::config::{Settings, APP_VERSION};
use strila::controller::{Controller, UiEvent};
use strila::gemini::{Ch, Level};
use strila::secrets::Secrets;
use strila::transcript::DialogueStore;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn emit(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn level_name(l: Level) -> &'static str {
    match l { Level::Info => "info", Level::Ok => "ok", Level::Warn => "warn", Level::Error => "error" }
}

fn ch_name(c: Ch) -> &'static str {
    match c { Ch::Src => "src", Ch::Tgt => "tgt" }
}

/// Накладає передані поля на типові налаштування; невідомі поля ігноруються.
fn merge_settings(patch: &Value) -> Result<Settings, String> {
    let mut base = serde_json::to_value(Settings::default()).map_err(|e| e.to_string())?;
    if let (Some(b), Some(p)) = (base.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            if b.contains_key(k) {
                b.insert(k.clone(), v.clone());
            }
        }
    }
    serde_json::from_value(base).map_err(|e| e.to_string())
}

fn main() {
    let verbose = std::env::var("STRILA_VERBOSE").map(|v| v == "1").unwrap_or(false);
    strila::logging::init(verbose);
    let ctrl = Arc::new(Controller::new());
    let rx = ctrl.take_rx();
    let (cmd_tx, cmd_rx) = channel::<Value>();
    std::thread::Builder::new().name("stdin".into()).spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(&line) {
                Ok(v) => { if cmd_tx.send(v).is_err() { break; } }
                Err(e) => emit(json!({"ev":"error","text":format!("bad command: {e}")})),
            }
        }
        let _ = cmd_tx.send(json!({"cmd":"quit"}));
    }).expect("stdin thread");

    emit(json!({"ev":"ready","version":APP_VERSION,"build":strila::config::build_id()}));
    let mut quitting = false;
    let mut last_levels = Instant::now();
    loop {
        // команди
        while let Ok(c) = cmd_rx.try_recv() {
            match c["cmd"].as_str().unwrap_or("") {
                "start" => {
                    if ctrl.running.load(Ordering::SeqCst) {
                        emit(json!({"ev":"error","text":"already running"}));
                        continue;
                    }
                    let s = match merge_settings(&c["settings"]) {
                        Ok(s) => s,
                        Err(e) => { emit(json!({"ev":"error","text":format!("settings: {e}")})); continue; }
                    };
                    let mut secrets: HashMap<String, String> = HashMap::new();
                    if let Some(m) = c["secrets"].as_object() {
                        for (k, v) in m {
                            if let Some(v) = v.as_str() { secrets.insert(k.clone(), v.to_string()); }
                        }
                    }
                    let dialogue = Arc::new(Mutex::new(DialogueStore::new(s.output_dir.clone())));
                    ctrl.paused.store(false, Ordering::Relaxed);
                    ctrl.start(s, dialogue, Arc::new(Secrets::in_memory(secrets)), None);
                }
                "stop" => ctrl.stop(),
                "pause" => ctrl.paused.store(c["on"].as_bool().unwrap_or(true), Ordering::Relaxed),
                "voice" => ctrl.voice.store(c["on"].as_bool().unwrap_or(true), Ordering::Relaxed),
                "quit" => { quitting = true; ctrl.stop(); }
                other => emit(json!({"ev":"error","text":format!("unknown cmd: {other}")})),
            }
        }
        if quitting && !ctrl.running.load(Ordering::SeqCst) {
            emit(json!({"ev":"bye"}));
            break;
        }
        // події контролера
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(ev) => match ev {
                UiEvent::Status(text, l) => emit(json!({"ev":"status","level":level_name(l),"text":text})),
                UiEvent::Log(text) => emit(json!({"ev":"log","text":text})),
                UiEvent::Line { ch, text, wall, lang } => emit(json!({"ev":"line","ch":ch_name(ch),"text":text,"wall":wall,"lang":lang})),
                UiEvent::Partial { ch, text } => emit(json!({"ev":"partial","ch":ch_name(ch),"text":text})),
                UiEvent::Levels { input, output } => {
                    if last_levels.elapsed() >= Duration::from_millis(250) {
                        last_levels = Instant::now();
                        emit(json!({"ev":"levels","in":input,"out":output}));
                    }
                }
                UiEvent::Metrics(m) => emit(json!({"ev":"metrics","elapsed":m.elapsed,"conn_age":m.conn_age,"conn":m.conn_label,
                    "reconnects":m.reconnects,"in_backlog":m.in_backlog,"out_backlog":m.out_backlog,"cost":m.cost})),
                UiEvent::State { running } => emit(json!({"ev":"state","running":running})),
            },
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_defaults_and_ignores_unknown() {
        let s = merge_settings(&json!({"source_lang":"uk","target_lang":"en","nonsense":1})).unwrap();
        assert_eq!(s.source_lang, "uk");
        assert_eq!(s.target_lang, "en");
        assert_eq!(s.model, Settings::default().model);
    }
}
