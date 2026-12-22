//! Koneksi IMAP yang putus atau membeku di tengah jalan, lewat proxy di depan server sungguhan (dev/live-tests.sh).
use crate::account::Active;
use crate::pim_live_tests::{imap, imap_on};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicI64, AtomicU16, AtomicU8, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PASS: u8 = 0;
const FREEZE: u8 = 1;
const CUT: u8 = 2;

/// Meneruskan koneksi ke server IMAP uji, lalu membeku atau memutus setelah sejumlah byte dari server.
struct Proxy {
    port: u16,
    mode: AtomicU8,
    left: AtomicI64,
    opened: AtomicU16,
}

impl Proxy {
    async fn start() -> Arc<Self> {
        let listen = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p = Arc::new(Proxy { port: listen.local_addr().unwrap().port(), mode: AtomicU8::new(PASS), left: AtomicI64::new(0), opened: AtomicU16::new(0) });
        let me = p.clone();
        let target: u16 = std::env::var("LETTRA_LIVE_IMAPS_PORT").ok().map_or(1993, |v| v.parse().unwrap());
        tokio::spawn(async move {
            loop {
                let (client, _) = listen.accept().await.unwrap();
                me.opened.fetch_add(1, SeqCst);
                let server = TcpStream::connect(("127.0.0.1", target)).await.unwrap();
                tokio::spawn(me.clone().relay(client, server));
            }
        });
        p
    }

    async fn relay(self: Arc<Self>, client: TcpStream, server: TcpStream) {
        let (mut cr, mut cw) = client.into_split();
        let (mut sr, mut sw) = server.into_split();
        let up = async { tokio::io::copy(&mut cr, &mut sw).await.map(|_| ()).unwrap_or(()) };
        let down = async {
            let mut buf = vec![0u8; 4096];
            loop {
                let Ok(n) = sr.read(&mut buf).await else { return };
                if n == 0 {
                    return;
                }
                let mut send = n;
                if self.mode.load(SeqCst) != PASS {
                    let left = self.left.fetch_sub(n as i64, SeqCst).max(0) as usize;
                    send = n.min(left);
                }
                if cw.write_all(&buf[..send]).await.is_err() {
                    return;
                }
                if send < n {
                    if self.mode.load(SeqCst) == CUT {
                        return;
                    }
                    // Membeku: soketnya tetap terbuka, tapi tidak ada yang datang lagi.
                    std::future::pending::<()>().await;
                }
            }
        };
        tokio::select! { _ = up => {}, _ = down => {} }
    }

    fn arm(&self, mode: u8, after: i64) {
        self.left.store(after, SeqCst);
        self.mode.store(mode, SeqCst);
    }
}

fn mail(folder: &str, n: usize) -> Vec<u8> {
    format!("From: Budi <budi@lettra.test>\r\nTo: uji@lettra.test\r\nSubject: Email {n}\r\nMessage-ID: <{n}.{folder}@lettra.test>\r\nDate: Tue, 22 Dec 2026 09:00:00 +0700\r\n\r\nIsi {n}\r\n").into_bytes()
}

fn local(a: &Active, folder: &str) -> BTreeSet<String> {
    a.db.lock().unwrap().emails_in(folder, 1000).unwrap().into_iter().map(|m| m.subject).collect()
}

async fn sync(a: &Active) -> Result<(), crate::jmap::Error> {
    let mut s = a.imap().await?;
    crate::imap::sync(&mut s, &a.db).await.map(|_| ())
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "butuh server uji lokal"]
async fn pim_live_imap_koneksi_putus_atau_beku() {
    crate::mailconf::set_stall(Duration::from_millis(500));
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let proxy = Proxy::start().await;
    let (a, other) = (imap_on(da.path(), proxy.port), imap(db.path()));
    let folder = format!("Uji-putus-{}", chrono::Utc::now().timestamp_millis());
    let mut o = other.imap().await.unwrap();
    crate::imap::create_child(&mut o, None, &folder).await.unwrap();
    let mut n = 0;
    for _ in 0..5 {
        n += 1;
        o.append(&folder, None, None, mail(&folder, n)).await.unwrap();
    }
    sync(&a).await.unwrap();
    assert_eq!(local(&a, &folder).len(), n);

    for mode in [FREEZE, CUT] {
        let mut broken = 0;
        for after in [0, 100, 250, 400, 600, 800, 1000, 1300, 1600, 2000] {
            n += 1;
            o.append(&folder, None, None, mail(&folder, n)).await.unwrap();
            let before = local(&a, &folder);
            drop(a.imap().await.unwrap());
            proxy.arm(mode, after);
            let start = Instant::now();
            let got = tokio::time::timeout(Duration::from_secs(8), sync(&a)).await.unwrap_or_else(|_| panic!("sinkron macet: mode {mode}, setelah {after} byte"));
            assert!(start.elapsed() < Duration::from_secs(4), "terlalu lama: mode {mode}, setelah {after} byte");
            assert!(local(&a, &folder).is_superset(&before), "email lokal hilang: mode {mode}, setelah {after} byte");
            if let Err(e) = got {
                assert!(matches!(e, crate::jmap::Error::Offline(_)), "harus dianggap offline supaya diulang: {e}");
                broken += 1;
            }
            // Jaringan pulih: putaran berikutnya langsung berhasil, tanpa memakai koneksi yang rusak.
            proxy.arm(PASS, 0);
            sync(&a).await.unwrap_or_else(|e| panic!("belum pulih: mode {mode}, setelah {after} byte: {e}"));
            assert_eq!(local(&a, &folder).len(), n, "mode {mode}, setelah {after} byte");
            let unread = a.db.lock().unwrap().mailboxes().unwrap().into_iter().find(|m| m.id == folder).unwrap().unread;
            assert_eq!(unread as usize, n, "jumlah belum dibaca: mode {mode}, setelah {after} byte");
        }
        assert!(broken >= 5, "proxy hanya mengganggu {broken} sinkron");
    }
    crate::imap::folder_op(&mut o, &other.db, "delete", &folder, "").await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "butuh server uji lokal"]
async fn pim_live_imap_idle_pulih_setelah_putus() {
    crate::mailconf::set_stall(Duration::from_secs(5));
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let proxy = Proxy::start().await;
    let (a, other) = (imap_on(da.path(), proxy.port), imap(db.path()));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        crate::imap::watch(&a, || {
            let _ = tx.send(());
            async {}
        })
        .await
    });
    let mut o = other.imap().await.unwrap();
    let mut told = async |why: &str| tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.unwrap_or_else(|_| panic!("tidak dikabari: {why}")).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    o.append("INBOX", None, None, mail("idle", 1)).await.unwrap();
    told("email baru saat IDLE").await;

    // Putus saat menunggu: byte berikutnya dari server memutus koneksi.
    proxy.arm(CUT, 0);
    o.append("INBOX", None, None, mail("idle", 2)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    proxy.arm(PASS, 0);
    told("email yang masuk selama putus").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    o.append("INBOX", None, None, mail("idle", 3)).await.unwrap();
    told("email baru setelah tersambung lagi").await;
    assert_eq!(proxy.opened.load(SeqCst), 2, "cukup sekali menyambung ulang");
    task.abort();
}
