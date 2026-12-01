import { useEffect, useRef, useState } from "react";
import { IconBold, IconItalic, IconLink, IconList, IconMaximize, IconMinus, IconPaperclip, IconSend, IconTrash, IconX } from "@tabler/icons-react";
import type { Backend, Upload } from "../data/backend";

export type Draft = { to: string; cc: string; bcc?: string; subject: string; html: string; inReplyTo: string | null; files?: Upload[] };

export const emptyDraft: Draft = { to: "", cc: "", subject: "", html: "", inReplyTo: null };
export const draftKey = (account: string) => `lettra.draft.${account}`;
/** Id email draft di server, disimpan terpisah dari isi draft. */
export const draftServerKey = (account: string) => `lettra.draft.server.${account}`;

const MAX_ATTACH = 20 * 1024 * 1024;

export const escapeHtml = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).split(",")[1] ?? "");
    r.onerror = () => reject(r.error);
    r.readAsDataURL(file);
  });
}

function Recipients({ id, label, value, onChange, addresses, autoFocus, extra }: {
  id: string; label: string; value: string; onChange: (v: string) => void; addresses: string[]; autoFocus?: boolean; extra?: React.ReactNode;
}) {
  const [focus, setFocus] = useState(false);
  const parts = value.split(",");
  const last = parts[parts.length - 1].trim().toLowerCase();
  const hits = focus && last.length > 0 ? addresses.filter((a) => a.toLowerCase().includes(last) && a.toLowerCase() !== last).slice(0, 5) : [];
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <input id={id} value={value} autoFocus={autoFocus} autoComplete="off" onChange={(e) => onChange(e.target.value)}
        onFocus={() => setFocus(true)} onBlur={() => setFocus(false)} />
      {extra}
      {hits.length > 0 && (
        <div className="suggest">
          {hits.map((a) => (
            <button key={a} onMouseDown={(e) => { e.preventDefault(); onChange([...parts.slice(0, -1).map((p) => p.trim()), a, ""].join(", ")); }}>{a}</button>
          ))}
        </div>
      )}
    </div>
  );
}

export function Composer({ draft, backend, addresses, onClose }: { draft: Draft; backend: Backend; addresses: string[]; onClose: () => void }) {
  const [to, setTo] = useState(draft.to);
  const [cc, setCc] = useState(draft.cc);
  const [bcc, setBcc] = useState(draft.bcc ?? "");
  const [showCc, setShowCc] = useState(!!draft.cc || !!draft.bcc);
  const [subject, setSubject] = useState(draft.subject);
  const [files, setFiles] = useState<Upload[]>(draft.files ?? []);
  const [size, setSize] = useState(0);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [min, setMin] = useState(false);
  const [big, setBig] = useState(false);
  const [link, setLink] = useState<string | null>(null);
  const editor = useRef<HTMLDivElement>(null);
  const range = useRef<Range | null>(null);
  const body = useRef(draft.html);

  const save = () => localStorage.setItem(draftKey(backend.account), JSON.stringify({ to, cc, bcc, subject, html: body.current, inReplyTo: draft.inReplyTo }));
  const discard = () => { localStorage.removeItem(draftKey(backend.account)); onClose(); };

  /** Simpan draft ke folder Draft di server supaya muncul di klien lain. */
  async function saveToServer() {
    try {
      const id = await backend.saveDraft({
        id: localStorage.getItem(draftServerKey(backend.account)),
        to, cc, bcc, subject,
        html: editor.current?.innerHTML ?? body.current,
        text: editor.current?.innerText ?? "",
        attachments: files,
      });
      localStorage.setItem(draftServerKey(backend.account), id);
    } catch (e) {
      // Tanpa koneksi draft tetap ada di localStorage; dicoba lagi saat ditutup berikutnya.
      console.warn("draft server gagal:", e);
    }
  }

  async function discardEverywhere() {
    const id = localStorage.getItem(draftServerKey(backend.account));
    localStorage.removeItem(draftServerKey(backend.account));
    if (id) await backend.discardDraft(id).catch(() => {});
    discard();
  }

  useEffect(() => {
    if (editor.current) {
      editor.current.innerHTML = draft.html;
      if (draft.to) editor.current.focus();
    }
  }, [draft]);
  useEffect(() => { save(); }, [to, cc, bcc, subject]);

  const format = (cmd: string, value?: string) => { editor.current?.focus(); document.execCommand(cmd, false, value); body.current = editor.current!.innerHTML; save(); };

  function applyLink() {
    const url = link?.trim() ?? "";
    setLink(null);
    if (!/^(https?:\/\/|mailto:)\S+$/i.test(url) || !range.current) return;
    const sel = window.getSelection()!;
    editor.current?.focus();
    sel.removeAllRanges();
    sel.addRange(range.current);
    format(range.current.collapsed ? "insertHTML" : "createLink", range.current.collapsed ? `<a href="${escapeHtml(url).replace(/"/g, "&quot;")}">${escapeHtml(url)}</a>` : url);
  }

  async function attach(list: FileList | null) {
    if (!list) return;
    let total = size;
    const added: Upload[] = [];
    for (const f of Array.from(list)) {
      total += f.size;
      if (total > MAX_ATTACH) { setError("Total lampiran maksimal 20 MB."); return; }
      added.push({ name: f.name, mime: f.type || "application/octet-stream", data: await readBase64(f) });
    }
    setSize(total);
    setFiles((old) => [...old, ...added]);
  }

  async function send() {
    setBusy(true);
    setError("");
    try {
      await backend.send({ to, cc, bcc, subject, html: editor.current!.innerHTML, text: editor.current!.innerText, inReplyTo: draft.inReplyTo, attachments: files });
      const draftId = localStorage.getItem(draftServerKey(backend.account));
      localStorage.removeItem(draftServerKey(backend.account));
      if (draftId) await backend.discardDraft(draftId).catch(() => {});
      discard();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  }

  return (
    <div className={`composer ${min ? "min" : ""} ${big ? "big" : ""}`} role="dialog" aria-label="Email baru"
      onKeyDown={(e) => { if ((e.metaKey || e.ctrlKey) && e.key === "Enter") send(); }}>
      <div className="composer-head">
        <b>Email baru<small>dari {backend.account}</small></b>
        <button className="icon-btn" aria-label="Kecilkan" onClick={() => setMin(!min)}><IconMinus size={16} /></button>
        <button className="icon-btn" aria-label="Perbesar" onClick={() => { setBig(!big); setMin(false); }}><IconMaximize size={15} /></button>
        <button className="icon-btn" aria-label="Tutup, draft disimpan" title="Tutup, draft disimpan" onClick={() => { save(); void saveToServer(); onClose(); }}><IconX size={16} /></button>
      </div>
      <Recipients id="to" label="Kepada" value={to} onChange={setTo} addresses={addresses} autoFocus={!draft.to}
        extra={!showCc && <button className="cc" onClick={() => setShowCc(true)}>Cc Bcc</button>} />
      {showCc && <>
        <Recipients id="cc" label="Cc" value={cc} onChange={setCc} addresses={addresses} />
        <Recipients id="bcc" label="Bcc" value={bcc} onChange={setBcc} addresses={addresses} />
      </>}
      <div className="field"><label htmlFor="subj">Subjek</label><input id="subj" value={subject} onChange={(e) => setSubject(e.target.value)} /></div>
      <div ref={editor} className="editor" contentEditable role="textbox" aria-multiline="true" aria-label="Isi email"
        onInput={() => { body.current = editor.current!.innerHTML; save(); }}
        onDrop={(e) => e.preventDefault()}
        onPaste={(e) => { e.preventDefault(); document.execCommand("insertText", false, e.clipboardData.getData("text/plain")); }} />
      {files.length > 0 && (
        <div className="files">
          {files.map((f, i) => (
            <span key={i}>{f.name}<button aria-label={`Hapus ${f.name}`} onClick={() => { setSize(size - Math.floor((f.data.length * 3) / 4)); setFiles(files.filter((_, j) => j !== i)); }}><IconX size={12} /></button></span>
          ))}
        </div>
      )}
      {link !== null && (
        <form className="linkbar" onSubmit={(e) => { e.preventDefault(); applyLink(); }}>
          <input autoFocus placeholder="https://" value={link} onChange={(e) => setLink(e.target.value)} aria-label="Alamat tautan" />
          <button type="submit" className="tool primary">Sisipkan</button>
        </form>
      )}
      {error && <p className="error composer-error" role="alert">{error}</p>}
      <div className="composer-foot">
        <button className="send" onClick={send} disabled={busy}>Kirim <IconSend size={15} /></button>
        <button className="icon-btn" aria-label="Tebal" onMouseDown={(e) => e.preventDefault()} onClick={() => format("bold")}><IconBold size={17} /></button>
        <button className="icon-btn" aria-label="Miring" onMouseDown={(e) => e.preventDefault()} onClick={() => format("italic")}><IconItalic size={17} /></button>
        <button className="icon-btn" aria-label="Daftar" onMouseDown={(e) => e.preventDefault()} onClick={() => format("insertUnorderedList")}><IconList size={17} /></button>
        <button className="icon-btn" aria-label="Tautan" onMouseDown={(e) => e.preventDefault()} onClick={() => {
          const s = window.getSelection();
          range.current = s && s.rangeCount && editor.current?.contains(s.anchorNode) ? s.getRangeAt(0).cloneRange() : null;
          if (range.current) setLink("");
        }}><IconLink size={17} /></button>
        <label className="icon-btn" aria-label="Lampirkan berkas" title="Lampirkan berkas">
          <IconPaperclip size={17} /><input type="file" multiple hidden onChange={(e) => { attach(e.target.files); e.target.value = ""; }} />
        </label>
        <span className="grow" />
        <button className="icon-btn" aria-label="Buang draft" title="Buang draft" onClick={() => void discardEverywhere()}><IconTrash size={17} /></button>
      </div>
    </div>
  );
}
