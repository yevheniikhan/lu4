//! Підставний HTTP-сервер для тестів: відповідь визначає замикання за шляхом і тілом запиту.
#![cfg(test)]

use std::io::{Read, Write};
use std::sync::Arc;

pub type Handler = Arc<dyn Fn(&str, &str) -> (u16, String) + Send + Sync>;

/// Запускає сервер і повертає його адресу (`http://127.0.0.1:порт`).
pub fn serve(handler: Handler) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let h = handler.clone();
            std::thread::spawn(move || handle(c, h));
        }
    });
    format!("http://{addr}")
}

fn handle(mut c: std::net::TcpStream, h: Handler) {
    let mut buf = vec![];
    let mut tmp = [0u8; 65536];
    let (head, body) = loop {
        let n = c.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
        let t = String::from_utf8_lossy(&buf).to_string();
        if let Some(i) = t.find("\r\n\r\n") {
            let len = t[..i].lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
            if buf.len() >= i + 4 + len {
                break (t[..i].to_string(), String::from_utf8_lossy(&buf[i + 4..i + 4 + len]).to_string());
            }
        }
    };
    let path = head.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
    let method = head.split(' ').next().unwrap_or("").to_string();
    let (status, mut out) = h(&format!("{method} {path}"), &body);
    // «@@Назва: значення» на початку відповіді додає заголовок
    let mut extra = String::new();
    while out.starts_with("@@") {
        let (line, rest) = out.split_once('\n').unwrap_or((&out, ""));
        extra.push_str(&format!("{}\r\n", &line[2..]));
        out = rest.to_string();
    }
    let reason = if status == 200 { "OK" } else { "Error" };
    let _ = write!(c, "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
}
