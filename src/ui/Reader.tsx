import { useEffect, useState } from "react";
import { IconAlertTriangle, IconArrowBackUp, IconArrowBackUpDouble, IconArrowForwardUp, IconDots, IconDownload, IconEye, IconFile, IconPrinter, IconStar } from "@tabler/icons-react";
import { ImagePreview } from "./ImagePreview";
import { Invitation } from "./Invitation";
import { SourceDialog } from "./SourceDialog";
import { assessLink } from "./linkSafety";
import type { EmailSource, Preview } from "../data/backend";
import type { Backend, Email, Opened } from "../data/backend";
import { MailFrame } from "../MailFrame";
import { Avatar } from "./Avatar";
import { ProtectionNote } from "./Protection";
import { ThreadItem } from "./ThreadItem";
import { longTime } from "./format";
import { t } from "../i18n";

export { Avatar };

const sizeLabel = (n: number) => (n > 1024 * 1024 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);

export function Reader({ backend, email, thread, onSelect, onRead, onStar, onLoaded, onShowCalendar, onCreateEvent, onCreateTask, onCreateNote, onReply, onReplyAll, onForward }: {
  backend: Backend; email: Email; thread: Email[]; onSelect: (m: Email) => void; onRead?: (m: Email) => void; onStar: () => void; onLoaded: (o: Opened | null) => void;
  onReply?: () => void; onReplyAll?: () => void; onForward?: () => void;
  onShowCalendar?: (dateLocal: string) => void;
  onCreateEvent?: (draft: { title: string; description: string }) => void;
  onCreateTask?: () => void;
  onCreateNote?: () => void;
}) {
  const [content, setContent] = useState<Opened | null>(null);
  const [remote, setRemote] = useState(false);
  const [more, setMore] = useState(false);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [receiptDone, setReceiptDone] = useState(false);
  const [preview, setPreview] = useState<{ data: Preview; name: string; blobId: string } | null>(null);
  const [again, setAgain] = useState(0);
  const [source, setSource] = useState<EmailSource | null>(null);
  const [trusted, setTrusted] = useState<string[]>([]);
  const [confirmLink, setConfirmLink] = useState<string | null>(null);

  useEffect(() => { backend.trustedSenders().then(setTrusted).catch(() => {}); }, [backend]);
  const senderTrusted = trusted.includes(email.fromEmail.toLowerCase());

  useEffect(() => {
    if (senderTrusted) setRemote(true);
  }, [senderTrusted]);

  useEffect(() => {
    let live = true;
    setError("");
    backend.open(email.id, remote)
      .then((o) => { if (live) { setContent(o); onLoaded(o); } })
      .catch((e) => live && setError(String(e)));
    return () => { live = false; };
  }, [backend, email.id, remote, again]);

  // Percakapan dibaca dari atas ke bawah: yang lebih lama di atas email ini, balasannya di bawah.
  const others = thread.filter((m) => m.id !== email.id).sort((a, b) => a.receivedAt.localeCompare(b.receivedAt));
  const earlier = others.filter((m) => m.receivedAt < email.receivedAt);
  const later = others.filter((m) => m.receivedAt >= email.receivedAt);
  const stack = (list: Email[], label: string) => list.length > 0 && (
    <div className="thread" role="group" aria-label={label}>
      {list.map((m) => <ThreadItem key={m.id} backend={backend} email={m} onOpen={() => onSelect(m)} onRead={onRead && (() => onRead(m))} />)}
    </div>
  );
  const many = `${email.to},${email.cc}`.split(",").filter((x) => x.trim()).length > 1;

  return (
    <>
    <div className="reader-scroll">
      <div className="print-only">
        <h1>{content?.subject || email.subject || t("(tanpa subjek)")}</h1>
        <p>{t("Dari:")}{" "}{email.fromName} &lt;{email.fromEmail}&gt;</p>
        <p>{t("Kepada:")}{" "}{email.to}</p>
        <p>{longTime(email.receivedAt)}</p>
        <pre style={{ whiteSpace: "pre-wrap" }}>{content?.text || email.preview}</pre>
      </div>
      <h1 className="subject">{content?.subject || email.subject || t("(tanpa subjek)")}</h1>
      {stack(earlier, t("Email sebelumnya dalam percakapan ini"))}
      <div className="sender">
        <Avatar name={email.fromName || email.fromEmail} size={40} />
        <div className="sender-main">
          <div className="sender-name"><b>{email.fromName || email.fromEmail}</b>{email.fromName && <span>&lt;{email.fromEmail}&gt;</span>}</div>
          <div className="sender-to">{t("Kepada:")}{" "}{email.to}{email.cc && ` · Cc: ${email.cc}`}</div>
          <time>{longTime(email.receivedAt)}</time>
        </div>
        <div className="sender-side">
          {onReply && <button className="icon-btn" title={t("Balas (R)")} aria-label={t("Balas")} onClick={onReply}><IconArrowBackUp size={18} /></button>}
          {onReplyAll && <button className="icon-btn" title={t("Balas semua")} aria-label={t("Balas semua")} onClick={onReplyAll}><IconArrowBackUpDouble size={18} /></button>}
          {onForward && <button className="icon-btn" title={t("Teruskan")} aria-label={t("Teruskan")} onClick={onForward}><IconArrowForwardUp size={18} /></button>}
          <button className={`icon-btn star ${email.flagged ? "on" : ""}`} aria-label={t("Bintang")} title={t("Bintang")} onClick={onStar}>
            <IconStar size={18} fill={email.flagged ? "currentColor" : "none"} />
          </button>
          <button className={`icon-btn ${more ? "on" : ""}`} aria-label={t("Opsi lainnya")} title={t("Opsi lainnya")} aria-expanded={more} onClick={() => setMore(!more)}><IconDots size={18} /></button>
        </div>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
      {content?.protection && <ProtectionNote backend={backend} emailId={email.id} value={content.protection} onSaved={() => setAgain((n) => n + 1)} />}
      <div className={`reader-actions ${more ? "open" : ""}`}>
        <button className="link" onClick={() => window.print()}><IconPrinter size={14} /> {" "}{t("Cetak")}</button>
        <button className="link" onClick={() => {
          setNote(t("Memuat sumber…"));
          backend.emailSource(email.id).then((src) => { setSource(src); setNote(""); }).catch((e) => setNote(String(e)));
        }}>{t("Lihat sumber")}</button>
        <button className="link" onClick={() => {
          setNote(t("Memblokir pengirim…"));
          backend.sieveBlockSender(email.fromEmail)
            .then(() => setNote(t("Pengirim {fromEmail} diblokir.", { fromEmail: email.fromEmail })))
            .catch((e) => setNote(String(e)));
        }}>{t("Blokir pengirim")}</button>
        <button className="link" onClick={() => {
          setNote(t("Menyimpan .eml…"));
          backend.saveEml(email.id).then((p) => setNote(t("Disimpan di {p}", { p }))).catch((e) => setNote(String(e)));
        }}>{t("Simpan .eml")}</button>
        {onCreateEvent && (
          <button className="link" onClick={() => onCreateEvent({ title: email.subject, description: (content?.text || email.preview).slice(0, 2000) })}>{t("Buat acara dari email")}</button>
        )}
        {onCreateTask && <button className="link" onClick={onCreateTask}>{t("Buat tugas")}</button>}
        {onCreateNote && <button className="link" onClick={onCreateNote}>{t("Buat catatan")}</button>}
        {content && content.attachments.filter((a) => !a.cid).length >= 2 && (
          <button className="link" onClick={() => {
            setNote(t("Menyimpan lampiran…"));
            backend.saveAllAttachments(email.id)
              .then((r) => setNote(t("{count} lampiran disimpan di {folder}", { count: r.count, folder: r.folder })))
              .catch((e) => setNote(String(e)));
          }}>{t("Simpan semua")}</button>
        )}
      </div>
      {content && content.attachments.filter((a) => !a.cid).length > 0 && (
        <div className="attachments">
          {content.attachments.filter((a) => !a.cid).map((a) => (
            <div key={a.blobId} className="attachment">
              <button className="attachment-main" onClick={() => {
                setNote("Mengunduh…");
                backend.saveAttachment(email.id, a.blobId).then((p) => setNote(t("Disimpan di {p}", { p }))).catch((e) => setNote(String(e)));
              }}>
                <IconFile size={20} /><span>{a.name}<small>{sizeLabel(a.size)}</small></span><IconDownload size={15} />
              </button>
              <button className="icon-btn" aria-label={t("Pratinjau {name}", { name: a.name })} onClick={() => {
                backend.attachmentPreview(email.id, a.blobId)
                  .then((data) => setPreview({ data, name: a.name, blobId: a.blobId }))
                  .catch((e) => setNote(String(e)));
              }}><IconEye size={15} /></button>
            </div>
          ))}
        </div>
      )}
      {note && <p className="note" role="status">{note}</p>}
      {content?.unsubscribe && (
        <p className="note">
          
          {t("Ada tautan berhenti berlangganan.")}{" "}
          <button className="link" onClick={() => {
            const link = content.unsubscribe!;
            backend.unsubscribe(link.url, link.oneClick)
              .then(() => setNote(t("Berhenti berlangganan berhasil.")))
              .catch((e) => setNote(String(e)));
          }}>{t("Berhenti berlangganan")}</button>
        </p>
      )}
      {content?.receiptRequested && !receiptDone && (
        <p className="note receipt">
          
          {t("Pengirim meminta tanda baca.")}{" "}
          <button className="link" onClick={() => {
            setNote(t("Mengirim tanda baca…"));
            backend.sendReceipt(email.id)
              .then(() => { setReceiptDone(true); setNote(t("Tanda baca terkirim.")); })
              .catch((e) => setNote(String(e)));
          }}>{t("Kirim tanda baca")}</button>{" · "}
          <button className="link" onClick={() => setReceiptDone(true)}>{t("Abaikan")}</button>
        </p>
      )}
      {content?.hasRemote && !remote && !senderTrusted && (
        <p className="note">
          
          {t("Gambar dari luar diblokir.")}{" "}
          <button className="link" onClick={() => setRemote(true)}>{t("Tampilkan gambar")}</button>{" · "}
          <button className="link" onClick={() => {
            backend.trustSender(email.fromEmail, true).then((list) => { setTrusted(list); setRemote(true); }).catch((e) => setNote(String(e)));
          }}>{t("Selalu tampilkan dari pengirim ini")}</button>
        </p>
      )}
      {content?.invitations?.map((inv) => (
        <Invitation key={inv.blobId} backend={backend} invitation={inv} onShowCalendar={onShowCalendar} />
      ))}
      {content ? <MailFrame html={content.html} allowRemote={remote} onOpenLink={(url) => {
        const verdict = assessLink("", url);
        if (verdict.level === "warn") { setConfirmLink(url); return; }
        backend.openLink(url).catch((e) => setNote(String(e)));
      }} /> : !error && <p className="note">{t("Memuat…")}</p>}
      {content && content.linkPairs && content.linkPairs.length > 0 && (
        <details className="links">
          <summary>{t("Tautan di email ini (")}{content.linkPairs.length})</summary>
          {content.linkPairs.map((pair) => {
            const verdict = assessLink(pair.text, pair.href);
            return (
              <div key={`${pair.text}-${pair.href}`} className="link-row">
                <button className="link" onClick={() => {
                  if (verdict.level === "warn") { setConfirmLink(pair.href); return; }
                  backend.openLink(pair.href).catch((e) => setNote(String(e)));
                }}>
                  {verdict.level === "warn" && <IconAlertTriangle size={13} />} {pair.text || pair.href}
                </button>
                {verdict.level === "warn" && <small className="warn-reasons">{verdict.reasons.join(" · ")}</small>}
                {confirmLink === pair.href && (
                  <div className="confirm-row">
                    <p className="note">{t("Tautan ini mencurigakan. Tetap buka?")}{" "}{pair.href}</p>
                    <button className="btn-line danger" onClick={() => { setConfirmLink(null); backend.openLink(pair.href).catch((e) => setNote(String(e))); }}>{t("Ya, buka")}</button>
                    <button className="btn-line" onClick={() => setConfirmLink(null)}>{t("Batal")}</button>
                  </div>
                )}
              </div>
            );
          })}
        </details>
      )}
      {source && <SourceDialog source={source} onClose={() => setSource(null)} />}
      {preview && (
        <ImagePreview preview={preview.data} name={preview.name} onClose={() => setPreview(null)}
          onDownload={() => { backend.saveAttachment(email.id, preview.blobId).then((p) => setNote(t("Disimpan di {p}", { p }))).catch((e) => setNote(String(e))); setPreview(null); }} />
      )}
      {stack(later, t("Balasan dalam percakapan ini"))}
    </div>
    {onReply && (
      <div className="reply-bar">
        <button className="reply-main" onClick={onReply}><IconArrowBackUp size={16} /><span>{t("Balas ke {name}", { name: email.fromName || email.fromEmail })}</span></button>
        {onReplyAll && many && <button className="btn-line" onClick={onReplyAll}><IconArrowBackUpDouble size={16} /> {t("Balas semua")}</button>}
        {onForward && <button className="btn-line" onClick={onForward}><IconArrowForwardUp size={16} /> {t("Teruskan")}</button>}
      </div>
    )}
    </>
  );
}
