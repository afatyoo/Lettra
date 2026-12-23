//! Klien ManageSieve (RFC 5804): menyimpan skrip Sieve untuk akun IMAP.
use crate::mailconf::{tcp, tls, Io, Security, ServerConf};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

/// Banyak server tidak punya layanan ini, jadi menunggunya tidak boleh lama.
const GREETING: Duration = Duration::from_secs(4);
const ANSWER: Duration = Duration::from_secs(15);
const MAX: usize = 1_000_000;

fn port() -> u16 {
    #[cfg(test)]
    if let Some(p) = std::env::var("LETTRA_LIVE_SIEVE_PORT").ok().and_then(|p| p.parse().ok()) {
        return p;
    }
    4190
}

type Line = Vec<String>;

struct Conn {
    io: BufReader<Box<dyn Io>>,
}

pub struct ManageSieve {
    conn: Conn,
    /// Ekstensi Sieve yang dikenal server, mis. `vacation`.
    pub extensions: Vec<String>,
}

/// Pecah satu baris menjadi token; string berkutip sudah dibuka.
fn tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        if c.is_whitespace() {
            continue;
        }
        let mut t = String::new();
        if c == '"' {
            while let Some(c) = it.next() {
                match c {
                    '"' => break,
                    '\\' => t.extend(it.next()),
                    _ => t.push(c),
                }
            }
        } else {
            t.push(c);
            while let Some(c) = it.next_if(|c| !c.is_whitespace()) {
                t.push(c);
            }
        }
        out.push(t);
    }
    out
}

/// Ukuran literal di akhir baris: `{12}` atau `{12+}`.
fn literal(line: &str) -> Option<(&str, usize)> {
    let (head, n) = line.strip_suffix('}')?.rsplit_once('{')?;
    Some((head, n.trim_end_matches('+').parse().ok()?))
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

impl Conn {
    fn new(io: Box<dyn Io>) -> Self {
        Conn { io: BufReader::new(io) }
    }

    async fn read_line(&mut self) -> Result<String, String> {
        let mut buf = Vec::new();
        let n = (&mut self.io).take(MAX as u64).read_until(b'\n', &mut buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Server Sieve menutup koneksi".into());
        }
        Ok(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string())
    }

    /// Baris jawaban sampai status OK; NO dan BYE menjadi error berisi pesan server.
    async fn response(&mut self) -> Result<Vec<Line>, String> {
        let mut out = Vec::new();
        loop {
            let mut line = self.read_line().await?;
            let word = line.split([' ', '(']).next().unwrap_or_default().to_ascii_uppercase();
            let mut parts = Vec::new();
            while let Some((head, n)) = literal(&line).map(|(h, n)| (h.to_string(), n)) {
                if n > MAX {
                    return Err("Skrip Sieve di server terlalu besar".into());
                }
                parts.extend(tokens(&head));
                let mut data = vec![0; n];
                self.io.read_exact(&mut data).await.map_err(|e| e.to_string())?;
                parts.push(String::from_utf8_lossy(&data).to_string());
                line = self.read_line().await?;
            }
            parts.extend(tokens(&line));
            match word.as_str() {
                "OK" => return Ok(out),
                "NO" | "BYE" => return Err(parts.pop().filter(|_| !parts.is_empty()).unwrap_or_else(|| "Permintaan ditolak server Sieve".into())),
                _ if out.len() > 10_000 => return Err("Jawaban server terpotong".into()),
                _ => out.push(parts),
            }
        }
    }

    async fn ask(&mut self, command: &str) -> Result<Vec<Line>, String> {
        tokio::time::timeout(ANSWER, async {
            let w = self.io.get_mut();
            w.write_all(format!("{command}\r\n").as_bytes()).await.map_err(|e| e.to_string())?;
            w.flush().await.map_err(|e| e.to_string())?;
            self.response().await
        })
        .await
        .map_err(|_| "Server tidak menjawab (waktu habis)".to_string())?
    }
}

fn capability<'a>(caps: &'a [Line], name: &str) -> Option<&'a str> {
    caps.iter().find(|l| l.first().is_some_and(|k| k.eq_ignore_ascii_case(name))).map(|l| l.get(1).map(String::as_str).unwrap_or_default())
}

async fn greet(io: Box<dyn Io>) -> Result<(Conn, Vec<Line>), String> {
    let mut c = Conn::new(io);
    let caps = tokio::time::timeout(GREETING, c.response()).await.map_err(|_| "Server tidak menjawab (waktu habis)".to_string())??;
    Ok((c, caps))
}

/// Password hanya dikirim lewat TLS, kecuali akun IMAP-nya memang diatur tanpa enkripsi.
async fn open(s: &ServerConf) -> Result<(Conn, Vec<Line>), String> {
    let host = s.host.trim();
    let dial = || async { tokio::time::timeout(GREETING, tcp(host, port())).await.map_err(|_| "Server tidak menjawab (waktu habis)".to_string())? };
    let pin = s.pinned_cert.as_deref();
    let Ok((mut c, caps)) = greet(Box::new(dial().await?)).await else {
        // Tidak ada sapaan: sebagian server memakai TLS sejak awal di port ini.
        return greet(Box::new(tls(host, pin, dial().await?).await?)).await;
    };
    if s.security == Security::None {
        return Ok((c, caps));
    }
    if capability(&caps, "STARTTLS").is_none() {
        return Err("Server Sieve tidak mendukung TLS".into());
    }
    c.ask("STARTTLS").await?;
    greet(Box::new(tls(host, pin, c.io.into_inner()).await?)).await
}

impl ManageSieve {
    pub async fn connect(s: &ServerConf, password: &str) -> Result<Self, String> {
        let (mut conn, caps) = open(s).await?;
        let plain = STANDARD.encode(format!("\0{}\0{password}", s.username));
        conn.ask(&format!("AUTHENTICATE \"PLAIN\" {}", quoted(&plain))).await.map_err(|m| format!("Login ke server Sieve ditolak: {m}"))?;
        let extensions = capability(&caps, "SIEVE").unwrap_or_default().split_whitespace().map(str::to_ascii_lowercase).collect();
        Ok(ManageSieve { conn, extensions })
    }

    /// Nama skrip dan apakah sedang aktif.
    pub async fn list(&mut self) -> Result<Vec<(String, bool)>, String> {
        let lines = self.conn.ask("LISTSCRIPTS").await?;
        Ok(lines.into_iter().filter_map(|l| { let active = l.get(1).is_some_and(|w| w.eq_ignore_ascii_case("ACTIVE")); l.into_iter().next().map(|n| (n, active)) }).collect())
    }

    pub async fn get(&mut self, name: &str) -> Result<String, String> {
        let lines = self.conn.ask(&format!("GETSCRIPT {}", quoted(name))).await?;
        Ok(lines.into_iter().flatten().next().unwrap_or_default())
    }

    /// Server memeriksa skripnya dulu; skrip yang salah ditolak dan yang lama tetap ada.
    pub async fn put(&mut self, name: &str, script: &str) -> Result<(), String> {
        self.conn.ask(&format!("PUTSCRIPT {} {{{}+}}\r\n{script}", quoted(name), script.len())).await.map(|_| ())
    }

    pub async fn activate(&mut self, name: &str) -> Result<(), String> {
        self.conn.ask(&format!("SETACTIVE {}", quoted(name))).await.map(|_| ())
    }

    pub async fn quit(mut self) {
        let _ = self.conn.ask("LOGOUT").await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(text: &'static [u8]) -> Result<Vec<Line>, String> {
        let (mut w, r) = tokio::io::duplex(4096);
        w.write_all(text).await.unwrap();
        drop(w);
        Conn::new(Box::new(r)).response().await
    }

    #[tokio::test]
    async fn jawaban_dengan_literal_dan_kutip() {
        let caps = read(b"\"IMPLEMENTATION\" \"x\"\r\n\"SIEVE\" \"fileinto vacation\"\r\n\"STARTTLS\"\r\nOK \"siap\"\r\n").await.unwrap();
        assert_eq!(capability(&caps, "sieve"), Some("fileinto vacation"));
        assert_eq!(capability(&caps, "STARTTLS"), Some(""));
        let script = read(b"{14}\r\nkeep;\r\nOK no\r\n\r\nOK\r\n").await.unwrap();
        assert_eq!(script[0][0], "keep;\r\nOK no\r\n");
        let list = read(b"\"a \\\"b\\\"\" ACTIVE\r\n\"c\"\r\nOK\r\n").await.unwrap();
        assert_eq!(list, vec![vec!["a \"b\"".to_string(), "ACTIVE".into()], vec!["c".into()]]);
    }

    #[tokio::test]
    async fn penolakan_membawa_pesan_server() {
        assert_eq!(read(b"NO (QUOTA) \"penuh\"\r\n").await.unwrap_err(), "penuh");
        assert_eq!(read(b"NO {5}\r\nsalah\r\n").await.unwrap_err(), "salah");
        assert!(read(b"NO\r\n").await.is_err());
        assert!(read(b"\"SIEVE\"\r\n").await.is_err());
    }
}
