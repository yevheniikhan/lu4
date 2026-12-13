//! Спільний HTTP-клієнт. ureq зібраний з native-tls (системне сховище сертифікатів Windows),
//! а в цьому режимі TLS-з'єднувач треба під'єднати до агента явно: без нього кожен https-запит
//! падає з «Unknown Scheme: cannot make HTTPS request because no TLS backend is configured».
//! Тому всі HTTP-запити програми мають іти через `agent_builder()` або `agent()`.
use std::sync::{Arc, OnceLock};

fn tls() -> Option<Arc<native_tls::TlsConnector>> {
    static TLS: OnceLock<Option<Arc<native_tls::TlsConnector>>> = OnceLock::new();
    TLS.get_or_init(|| match native_tls::TlsConnector::new() {
        Ok(c) => Some(Arc::new(c)),
        Err(e) => {
            log::error!("TLS недоступний: {e}");
            None
        }
    })
    .clone()
}

/// Будівник агента з TLS і назвою програми в User-Agent; тайм-аути задає той, хто викликає.
pub fn agent_builder() -> ureq::AgentBuilder {
    // HTTPS_PROXY / ALL_PROXY з оточення, якщо задані (корпоративні мережі); інакше напряму
    let b = ureq::AgentBuilder::new()
        .user_agent(&format!("STRILA/{}", env!("CARGO_PKG_VERSION")))
        .try_proxy_from_env(true);
    match tls() {
        Some(c) => b.tls_connector(c),
        None => b,
    }
}

/// Агент для коротких запитів (OAuth-токени тощо).
pub fn agent() -> ureq::Agent {
    agent_builder()
        .timeout_connect(std::time::Duration::from_secs(20))
        .timeout_read(std::time::Duration::from_secs(60))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Локальний «сервер», що приймає з'єднання й відповідає не-TLS байтами: запит доходить до кроку TLS.
    fn junk_server() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let mut c = c;
                let _ = c.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
            }
        });
        format!("https://127.0.0.1:{port}/")
    }

    fn err(a: ureq::Agent, url: &str) -> String {
        a.get(url).call().unwrap_err().to_string()
    }

    /// Регресія 0.3.0/0.3.1: без явного TLS-з'єднувача ureq відмовляв ще до рукостискання.
    #[test]
    fn https_has_tls_backend() {
        let url = junk_server();
        let bare = err(ureq::AgentBuilder::new().build(), &url);
        assert!(bare.contains("TLS backend"), "контрольна перевірка: {bare}");
        let ours = err(agent(), &url);
        assert!(!ours.contains("TLS backend") && !ours.contains("Unknown Scheme"), "{ours}");
    }
}
