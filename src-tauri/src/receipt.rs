//! Tanda baca (MDN, RFC 8098) untuk akun tanpa JMAP: disusun di sini, dikirim lewat SMTP atau Exchange.
use crate::account::Active;
use crate::jmap::Error;
use base64::{Engine, engine::general_purpose::STANDARD};
use mail_parser::MessageParser;

pub const SENT: &str = "$mdnsent";

pub fn already_sent(keywords: &[String]) -> bool {
    keywords.iter().any(|k| k.eq_ignore_ascii_case(SENT))
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

fn wrap(data: &str) -> String {
    let b = STANDARD.encode(data);
    b.as_bytes().chunks(76).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect::<Vec<_>>().join("\r\n")
}

/// Alamat yang meminta tanda baca dan isi emailnya. `raw` cukup berisi header email asli.
pub fn build(raw: &[u8], me: &str, date: &str) -> Result<(lettre::Address, String), Error> {
    let msg = MessageParser::default().parse_headers(raw).ok_or_else(|| Error::Rejected("Email tidak ditemukan".into()))?;
    let asked = msg.header_raw("Disposition-Notification-To").unwrap_or_default();
    // Header mentah dibaca sebagai alamat lewat header To buatan.
    let probe = format!("To: {}\r\n\r\n", clean(asked).trim());
    let to = MessageParser::default().parse_headers(probe.as_bytes()).and_then(|m| m.to().and_then(|a| a.first().and_then(|a| a.address().map(str::to_string))));
    let to: lettre::Address = to.and_then(|a| a.parse().ok()).ok_or_else(|| Error::Rejected("Alamat peminta tanda baca tidak valid".into()))?;
    let domain = me.split('@').nth(1).unwrap_or("lettra.local");
    let mark = crate::auth::pkce::random_token();
    let original = msg.message_id().map(clean).filter(|m| !m.is_empty());
    let line = |name: &str| original.as_ref().map(|m| format!("{name}: <{m}>\r\n")).unwrap_or_default();
    let text = wrap("Email Anda sudah dibaca.\r\n");
    let mail = format!(
        "From: <{me}>\r\nTo: <{to}>\r\nSubject: Tanda baca\r\nDate: {date}\r\nMessage-ID: <{mark}@{domain}>\r\n{}{}MIME-Version: 1.0\r\n\
         Content-Type: multipart/report; report-type=disposition-notification; boundary=\"{mark}\"\r\n\r\n\
         --{mark}\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{text}\r\n\
         --{mark}\r\nContent-Type: message/disposition-notification\r\n\r\n\
         Reporting-UA: Lettra\r\nFinal-Recipient: rfc822; {me}\r\n{}Disposition: manual-action/MDN-sent-manually; displayed\r\n\r\n--{mark}--\r\n",
        line("In-Reply-To"), line("References"), line("Original-Message-ID"),
    );
    Ok((to, mail))
}

pub async fn send(a: &Active, id: &str) -> Result<(), Error> {
    let known = a.db.lock().unwrap_or_else(|p| p.into_inner()).email(id)?.ok_or_else(|| Error::Rejected("Email tidak ditemukan".into()))?;
    if already_sent(&known.keywords) {
        return Ok(());
    }
    let conf = a.mail().cloned().ok_or_else(|| Error::Rejected("Bukan akun IMAP".into()))?;
    let raw = if a.is_pop3() {
        crate::pop3::raw(&a.db, id)?
    } else if a.is_ews() {
        crate::ews::raw(&a.ews()?, id).await?
    } else {
        crate::imap::header(&mut *a.imap().await?, id).await?
    };
    let me: lettre::Address = a.account.email.parse().map_err(|_| Error::Rejected(format!("Alamat tidak valid: {}", a.account.email)))?;
    let (to, mail) = build(&raw, me.as_ref(), &chrono::Utc::now().to_rfc2822())?;
    if a.is_ews() {
        crate::ews::send_mime(&a.ews()?, mail.as_bytes()).await?;
    } else {
        let envelope = lettre::address::Envelope::new(Some(me), vec![to]).map_err(|e| Error::Rejected(e.to_string()))?;
        let mut c = crate::mailconf::smtp_open(&conf.smtp, &a.password()?).await.map_err(crate::smtp::send_error)?;
        crate::mailconf::smtp_send(&mut c, &envelope, mail.as_bytes()).await.map_err(crate::smtp::send_error)?;
    }
    // Tanda bacanya sudah terkirim: gagal menandai tidak boleh terlihat sebagai gagal kirim.
    if a.is_imap() {
        if let Ok(mut s) = a.imap().await {
            let _ = crate::imap::mark(&mut s, id, "$MDNSent").await;
        }
    }
    let _ = a.db.lock().unwrap_or_else(|p| p.into_inner()).set_keyword(id, SENT, true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_parser::MimeHeaders;

    #[test]
    fn laporan_menyebut_email_asli() {
        let raw = b"From: Budi <budi@x.test>\r\nDisposition-Notification-To: \"Budi, S\" <budi@x.test>\r\nMessage-ID: <abc@x.test>\r\nSubject: Hai\r\n\r\n";
        let (to, mail) = build(raw, "saya@y.test", "Thu, 24 Dec 2026 10:00:00 +0000").unwrap();
        assert_eq!(to.to_string(), "budi@x.test");
        assert!(mail.contains("Original-Message-ID: <abc@x.test>\r\n") && mail.contains("In-Reply-To: <abc@x.test>\r\n"));
        let m = MessageParser::default().parse(mail.as_bytes()).unwrap();
        assert_eq!(m.body_text(0).unwrap().trim(), "Email Anda sudah dibaca.");
        assert!(m.content_type().unwrap().subtype() == Some("report"));
    }

    #[test]
    fn tanpa_alamat_ditolak() {
        assert!(build(b"Subject: x\r\n\r\n", "saya@y.test", "").is_err());
        assert!(build(b"Disposition-Notification-To: bukan alamat\r\n\r\n", "saya@y.test", "").is_err());
    }
}
