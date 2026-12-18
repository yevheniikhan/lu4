//! Трансляція субтитрів через MQTT: кожна завершена фраза (і, за бажання, проміжний текст)
//! публікується як JSON у `<topic>/original` і `<topic>/translation`; стан у `<topic>/status` (retained,
//! з «останньою волею» offline). Підходить для табло, OBS, Home Assistant, Node-RED тощо.

use rumqttc::{Client, Event, LastWill, MqttOptions, Packet, QoS, Transport};
use serde_json::json;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PASSWORD_SECRET: &str = "mqtt_password";
pub const PASSWORD_SECRET2: &str = "mqtt2_password";

#[derive(Clone, Debug)]
pub struct MqttCfg {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub user: String,
    pub password: String,
    pub topic: String,
    pub client_id: String,
    pub qos: u8,
}

impl MqttCfg {
    pub fn from_settings(s: &crate::config::Settings, password: String) -> Self {
        Self { host: s.mqtt_host.trim().to_string(), port: s.mqtt_port, tls: s.mqtt_tls, user: s.mqtt_user.trim().to_string(), password,
               topic: s.mqtt_topic.trim().trim_end_matches('/').to_string(), client_id: s.mqtt_client_id.trim().to_string(), qos: s.mqtt_qos }
    }

    /// Другий брокер.
    pub fn second(s: &crate::config::Settings, password: String) -> Self {
        Self { host: s.mqtt2_host.trim().to_string(), port: s.mqtt2_port, tls: s.mqtt2_tls, user: s.mqtt2_user.trim().to_string(), password,
               topic: s.mqtt2_topic.trim().trim_end_matches('/').to_string(), client_id: s.mqtt2_client_id.trim().to_string(), qos: s.mqtt_qos }
    }
}

/// Чи проходить фраза фільтр брокера: «all», «orig», «tr» або код мови.
pub fn passes(filter: &str, original: bool, lang: &str) -> bool {
    match filter {
        "" | "all" => true,
        "orig" => original,
        "tr" => !original,
        code => crate::gemini::base_lang(code) == crate::gemini::base_lang(lang),
    }
}

/// Усі ввімкнені брокери (до двох), кожен зі своїм фільтром.
#[derive(Default)]
pub struct Hub {
    pubs: Vec<(Publisher, String)>,
}

impl Hub {
    /// Підключення до ввімкнених брокерів; помилки повертаються окремо, решта працює.
    pub fn start(s: &crate::config::Settings, secrets: &crate::secrets::Secrets) -> (Self, Vec<String>) {
        let mut hub = Hub::default();
        let mut errs = vec![];
        let mut add = |cfg: MqttCfg, filter: &str| match Publisher::start(cfg) {
            Ok(p) => hub.pubs.push((p, filter.to_string())),
            Err(e) => errs.push(e),
        };
        if s.mqtt_enabled { add(MqttCfg::from_settings(s, secrets.get(PASSWORD_SECRET)), &s.mqtt_filter); }
        if s.mqtt2_enabled { add(MqttCfg::second(s, secrets.get(PASSWORD_SECRET2)), &s.mqtt2_filter); }
        (hub, errs)
    }

    /// Окремі з'єднання (наприклад, для рецензованих субтитрів): ID клієнта з суфіксом, щоб брокер не
    /// розірвав основне з'єднання з тим самим ID.
    pub fn start_suffixed(s: &crate::config::Settings, secrets: &crate::secrets::Secrets, suffix: &str) -> (Self, Vec<String>) {
        let mut s = s.clone();
        let base = |id: &str| if id.trim().is_empty() { format!("strila-{}", std::process::id()) } else { id.trim().to_string() };
        s.mqtt_client_id = format!("{}{suffix}", base(&s.mqtt_client_id));
        s.mqtt2_client_id = format!("{}{suffix}2", base(&s.mqtt2_client_id));
        Self::start(&s, secrets)
    }

    /// Рецензований (вичитаний) субтитр: тема «…/reviewed».
    pub fn reviewed(&self, lang: &str, text: &str, wall: f64) {
        for (p, f) in &self.pubs {
            if passes(f, true, lang) { p.reviewed(lang, text, wall); }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pubs.is_empty()
    }

    pub fn line(&self, original: bool, partial: bool, lang: &str, dir: &str, text: &str, wall: f64) {
        for (p, f) in &self.pubs {
            if passes(f, original, lang) { p.line(original, partial, lang, dir, text, wall); }
        }
    }

    pub fn state(&self, running: bool, dir: &str) {
        for (p, _) in &self.pubs { p.state(running, dir); }
    }
}

fn qos(n: u8) -> QoS {
    match n { 1 => QoS::AtLeastOnce, 2 => QoS::ExactlyOnce, _ => QoS::AtMostOnce }
}

/// Корінь теми без символів підстановки.
pub fn valid_topic(t: &str) -> bool {
    !t.is_empty() && !t.contains(['#', '+', '\0']) && t.len() < 200
}

enum Msg {
    Publish(String, Vec<u8>, bool),
    Stop,
}

pub struct Publisher {
    tx: Sender<Msg>,
    topic: String,
    pub last_error: Arc<Mutex<Option<String>>>,
}

impl Publisher {
    pub fn start(cfg: MqttCfg) -> Result<Self, String> {
        if cfg.host.is_empty() {
            return Err("MQTT host is empty".into());
        }
        if !valid_topic(&cfg.topic) {
            return Err("MQTT topic must not be empty or contain # or +".into());
        }
        let id = if cfg.client_id.is_empty() { format!("strila-{}", std::process::id()) } else { cfg.client_id.clone() };
        let mut o = MqttOptions::new(id, cfg.host.clone(), cfg.port);
        o.set_keep_alive(Duration::from_secs(30));
        o.set_clean_session(true);
        if !cfg.user.is_empty() {
            o.set_credentials(cfg.user.clone(), cfg.password.clone());
        }
        if cfg.tls {
            o.set_transport(Transport::Tls(rumqttc::TlsConfiguration::Native));
        }
        let status = format!("{}/status", cfg.topic);
        o.set_last_will(LastWill::new(&status, json!({"state": "offline"}).to_string(), QoS::AtLeastOnce, true));
        let (client, mut conn) = Client::new(o, 256);
        let last_error = Arc::new(Mutex::new(None));
        let le = last_error.clone();
        // цикл подій мережі
        std::thread::Builder::new().name("mqtt-net".into()).spawn(move || {
            for ev in conn.iter() {
                match ev {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => *le.lock().unwrap() = None,
                    Ok(_) => {}
                    Err(e) => {
                        let msg = e.to_string();
                        log::warn!("mqtt: {msg}");
                        *le.lock().unwrap() = Some(msg);
                        if matches!(e, rumqttc::ConnectionError::RequestsDone) {
                            break;
                        }
                        std::thread::sleep(Duration::from_secs(3));
                    }
                }
            }
        }).map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel::<Msg>();
        let q = qos(cfg.qos);
        let status2 = status.clone();
        std::thread::Builder::new().name("mqtt-pub".into()).spawn(move || {
            let _ = client.publish(&status2, QoS::AtLeastOnce, true, json!({"state": "online"}).to_string());
            while let Ok(m) = rx.recv() {
                match m {
                    Msg::Publish(topic, payload, retain) => {
                        if let Err(e) = client.try_publish(topic, q, retain, payload) {
                            log::warn!("mqtt publish: {e}");
                        }
                    }
                    Msg::Stop => {
                        let _ = client.publish(&status2, QoS::AtLeastOnce, true, json!({"state": "stopped"}).to_string());
                        std::thread::sleep(Duration::from_millis(300));
                        let _ = client.disconnect();
                        break;
                    }
                }
            }
        }).map_err(|e| e.to_string())?;
        Ok(Self { tx, topic: cfg.topic, last_error })
    }

    /// Фраза субтитрів. `original`: оригінал чи переклад; `partial`: проміжний текст.
    pub fn line(&self, original: bool, partial: bool, lang: &str, dir: &str, text: &str, wall: f64) {
        let sub = if original { "original" } else { "translation" };
        let payload = json!({
            "type": if partial { "partial" } else { "line" },
            "channel": sub, "lang": lang, "direction": dir, "text": text, "time": wall,
        }).to_string();
        let _ = self.tx.send(Msg::Publish(format!("{}/{sub}", self.topic), payload.into_bytes(), false));
    }

    pub fn reviewed(&self, lang: &str, text: &str, wall: f64) {
        let payload = json!({"type": "line", "channel": "reviewed", "lang": lang, "text": text, "time": wall}).to_string();
        let _ = self.tx.send(Msg::Publish(format!("{}/reviewed", self.topic), payload.into_bytes(), false));
    }

    pub fn state(&self, running: bool, dir: &str) {
        let payload = json!({"state": if running { "running" } else { "stopped" }, "direction": dir}).to_string();
        let _ = self.tx.send(Msg::Publish(format!("{}/status", self.topic), payload.into_bytes(), true));
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

/// Перевірка з'єднання: підключитися, опублікувати тестове повідомлення, дочекатися підтвердження.
pub fn test(cfg: MqttCfg) -> Result<(), String> {
    if !valid_topic(&cfg.topic) {
        return Err("invalid topic".into());
    }
    let mut o = MqttOptions::new(format!("strila-test-{}", std::process::id()), cfg.host.clone(), cfg.port);
    o.set_keep_alive(Duration::from_secs(10));
    if !cfg.user.is_empty() {
        o.set_credentials(cfg.user.clone(), cfg.password.clone());
    }
    if cfg.tls {
        o.set_transport(Transport::Tls(rumqttc::TlsConfiguration::Native));
    }
    let (client, mut conn) = Client::new(o, 10);
    client.publish(format!("{}/test", cfg.topic), QoS::AtLeastOnce, false, json!({"test": "STRILA"}).to_string()).map_err(|e| e.to_string())?;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    for ev in conn.iter() {
        match ev {
            Ok(Event::Incoming(Packet::PubAck(_))) => {
                let _ = client.disconnect();
                return Ok(());
            }
            Ok(Event::Incoming(Packet::ConnAck(a))) if a.code != rumqttc::ConnectReturnCode::Success => return Err(format!("{:?}", a.code)),
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
        if std::time::Instant::now() > deadline {
            return Err("timeout".into());
        }
    }
    Err("connection closed".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn filters_route_by_channel_and_language() {
        use super::passes;
        assert!(passes("all", true, "uk"));
        assert!(passes("orig", true, "en") && !passes("orig", false, "en"));
        assert!(passes("tr", false, "en") && !passes("tr", true, "en"));
        assert!(passes("uk", true, "uk-UA") && !passes("uk", false, "en"));
    }

    use super::*;

    #[test]
    fn topics() {
        assert!(valid_topic("strila/subtitles"));
        assert!(!valid_topic("STRILA/#"));
        assert!(!valid_topic(""));
    }

    /// Справжній брокер: STRILA_MQTT_TEST=host:port
    #[test]
    fn live_broker() {
        let Ok(hp) = std::env::var("STRILA_MQTT_TEST") else { return };
        let (h, p) = hp.split_once(':').unwrap();
        let cfg = MqttCfg { host: h.into(), port: p.parse().unwrap(), tls: false, user: String::new(), password: String::new(),
                            topic: "strilatest".into(), client_id: String::new(), qos: 1 };
        test(cfg.clone()).unwrap();
        let pubr = Publisher::start(cfg).unwrap();
        pubr.line(false, false, "uk", "en>uk", "Привіт", 1.0);
        std::thread::sleep(Duration::from_millis(800));
        assert!(pubr.last_error.lock().unwrap().is_none());
    }
}
