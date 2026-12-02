import { useEffect, useState } from "react";
import { IconDownload, IconFile, IconStar } from "@tabler/icons-react";
import type { Backend, Email, Opened } from "../data/backend";
import { MailFrame } from "../MailFrame";
import { avatarColor, initials, longTime, shortTime } from "./format";

export function Avatar({ name, size = 32 }: { name: string; size?: number }) {
  return <span className="avatar" style={{ ...avatarColor(name), width: size, height: size }}>{initials(name)}</span>;
}

const sizeLabel = (n: number) => (n > 1024 * 1024 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);

export function Reader({ backend, email, thread, onSelect, onStar, onLoaded }: {
  backend: Backend; email: Email; thread: Email[]; onSelect: (m: Email) => void; onStar: () => void; onLoaded: (o: Opened | null) => void;
}) {
  const [content, setContent] = useState<Opened | null>(null);
  const [remote, setRemote] = useState(false);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [receiptDone, setReceiptDone] = useState(false);

  useEffect(() => {
    let live = true;
    setError("");
    backend.open(email.id, remote)
      .then((o) => { if (live) { setContent(o); onLoaded(o); } })
      .catch((e) => live && setError(String(e)));
    return () => { live = false; };
  }, [backend, email.id, remote]);

  return (
    <div className="reader-scroll">
      <div className="sender">
        <Avatar name={email.fromName} size={38} />
        <div className="sender-main">
          <b>{email.fromName}</b>
          <div>Kepada: {email.to}{email.cc && ` · Cc: ${email.cc}`} · {email.fromEmail}</div>
        </div>
        <div className="sender-side">
          {longTime(email.receivedAt)}
          <button className={`star ${email.flagged ? "on" : ""}`} aria-label="Bintang" onClick={onStar}>
            <IconStar size={17} fill={email.flagged ? "currentColor" : "none"} />
          </button>
        </div>
      </div>
      <h1 className="subject">{email.subject || "(tanpa subjek)"}</h1>
      {error && <p className="error" role="alert">{error}</p>}
      {content && content.attachments.filter((a) => !a.cid).length > 0 && (
        <div className="attachments">
          {content.attachments.filter((a) => !a.cid).map((a) => (
            <button key={a.blobId} className="attachment" onClick={() => {
              setNote("Mengunduh…");
              backend.saveAttachment(email.id, a.blobId).then((p) => setNote(`Disimpan di ${p}`)).catch((e) => setNote(String(e)));
            }}>
              <IconFile size={20} /><span>{a.name}<small>{sizeLabel(a.size)}</small></span><IconDownload size={15} />
            </button>
          ))}
        </div>
      )}
      {note && <p className="note">{note}</p>}
      {content?.unsubscribe && (
        <p className="note">
          Ada tautan berhenti berlangganan.{" "}
          <button className="link" onClick={() => {
            const link = content.unsubscribe!;
            backend.unsubscribe(link.url, link.oneClick)
              .then(() => setNote("Berhenti berlangganan berhasil."))
              .catch((e) => setNote(String(e)));
          }}>Berhenti berlangganan</button>
        </p>
      )}
      {content?.receiptRequested && !receiptDone && (
        <p className="note receipt">
          Pengirim meminta tanda baca.{" "}
          <button className="link" onClick={() => {
            setNote("Mengirim tanda baca…");
            backend.sendReceipt(email.id)
              .then(() => { setReceiptDone(true); setNote("Tanda baca terkirim."); })
              .catch((e) => setNote(String(e)));
          }}>Kirim tanda baca</button>{" · "}
          <button className="link" onClick={() => setReceiptDone(true)}>Abaikan</button>
        </p>
      )}
      {content?.hasRemote && !remote && (
        <p className="note">Gambar dari luar diblokir. <button className="link" onClick={() => setRemote(true)}>Tampilkan gambar</button></p>
      )}
      {content ? <MailFrame html={content.html} allowRemote={remote} onOpenLink={(url) => backend.openLink(url).catch((e) => setNote(String(e)))} /> : !error && <p className="note">Memuat…</p>}
      {content && content.links.length > 0 && (
        <details className="links">
          <summary>Tautan di email ini ({content.links.length})</summary>
          {content.links.map((l) => <button key={l} onClick={() => backend.openLink(l).catch((e) => setNote(String(e)))}>{l}</button>)}
        </details>
      )}
      {thread.length > 1 && (
        <div className="thread">
          <h3>Dalam percakapan ini</h3>
          {thread.filter((m) => m.id !== email.id).map((m) => (
            <button key={m.id} onClick={() => onSelect(m)}>
              <Avatar name={m.fromName} size={24} /><b>{m.fromName}</b><span>{m.preview}</span><time>{shortTime(m.receivedAt)}</time>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
