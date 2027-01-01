import { useEffect, useState } from "react";
import { IconChevronDown, IconPaperclip } from "@tabler/icons-react";
import { MailFrame } from "../MailFrame";
import type { Backend, Email, Opened } from "../data/backend";
import { t } from "../i18n";
import { ProtectionNote } from "./Protection";
import { Avatar } from "./Avatar";
import { longTime, shortTime } from "./format";
import { assessLink } from "./linkSafety";

/** Satu email lain dalam percakapan: baris ringkas yang isinya terbuka di tempat. */
export function ThreadItem({ backend, email, onOpen, onRead }: { backend: Backend; email: Email; onOpen: () => void; onRead?: () => void }) {
  const [expanded, setExpanded] = useState(false);
  const [content, setContent] = useState<Opened | null>(null);
  const [remote, setRemote] = useState(false);
  const [error, setError] = useState("");
  const [risky, setRisky] = useState<string | null>(null);

  useEffect(() => {
    if (!expanded) return;
    let live = true;
    setError("");
    backend.open(email.id, remote).then((o) => { if (live) setContent(o); }).catch((e) => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [backend, email.id, expanded, remote]);

  const visit = (url: string) => { setRisky(null); backend.openLink(url).catch((e) => setError(String(e))); };
  const name = email.fromName || email.fromEmail;
  return (
    <div className={`thread-item ${expanded ? "open" : ""} ${email.unread ? "unread" : ""}`}>
      <button className="thread-head" aria-expanded={expanded} onClick={() => { if (!expanded && email.unread) onRead?.(); setExpanded(!expanded); }}>
        <Avatar name={name} size={28} />
        <span className="thread-text"><b>{name}</b><span>{expanded ? `${t("Kepada:")} ${email.to}` : email.preview || (email.encrypted ? t("Email terenkripsi") : "")}</span></span>
        {email.hasAttachment && <IconPaperclip size={13} />}
        <time>{expanded ? longTime(email.receivedAt) : shortTime(email.receivedAt)}</time>
        <IconChevronDown size={15} className="thread-chevron" />
      </button>
      {expanded && (
        <div className="thread-body">
          {error && <p className="error" role="alert">{error}</p>}
          {content?.protection && <ProtectionNote backend={backend} emailId={email.id} value={content.protection} onSaved={() => { backend.open(email.id, remote).then(setContent).catch((e) => setError(String(e))); }} />}
          {content?.hasRemote && !remote && <p className="note">{t("Gambar dari luar diblokir.")}{" "}<button className="link" onClick={() => setRemote(true)}>{t("Tampilkan gambar")}</button></p>}
          {risky && (
            <div className="confirm-row">
              <p className="note">{t("Tautan ini mencurigakan. Tetap buka?")}{" "}{risky}</p>
              <button className="btn-line danger" onClick={() => visit(risky)}>{t("Ya, buka")}</button>
              <button className="btn-line" onClick={() => setRisky(null)}>{t("Batal")}</button>
            </div>
          )}
          {content ? <MailFrame html={content.html} allowRemote={remote} onOpenLink={(url, text) => (assessLink(text, url).level === "warn" ? setRisky(url) : visit(url))} />
            : !error && <p className="note">{t("Memuat…")}</p>}
          <button className="link thread-full" onClick={onOpen}>{email.hasAttachment ? t("Buka email ini dan lampirannya") : t("Buka email ini")}</button>
        </div>
      )}
    </div>
  );
}
