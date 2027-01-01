import { EMPTY_LIBRARY, signatureBlock, signatureFor, type SignatureLibrary } from "./signatures";
import { useEffect, useRef, useState } from "react";
import { IconBold, IconClock, IconDots, IconItalic, IconLink, IconList, IconLock, IconLockOpen, IconMaximize, IconMinus, IconPaperclip, IconSend, IconTemplate, IconTrash, IconX } from "@tabler/icons-react";
import type { Backend, CryptChoice, CryptMethod, Identity, Outgoing, Upload } from "../data/backend";
import { KeyLookup } from "./KeyLookup";
import { methodName } from "./Protection";
import { Recipients, wrongAddresses, parseAddress } from "./Recipients";
import { extractCidImages, fileSizeLabel, linkUrl, mentionsAttachment, readBase64 } from "./composeHelpers";
import { draftResult, dropDraft, dropServerCopy, newDraftId, onDraftsChanged, pushDraft, saveDraft, serverIdOf, type SaveResult } from "./draftStore";
import { scheduleLabel } from "./schedule";
import { ScheduleMenu } from "./ScheduleMenu";
import { TemplateMenu } from "./TemplateMenu";
import { insertTemplate, quoteStart, templateBody } from "./templates";
import { modKey } from "./commands";
import { t } from "../i18n";

export type Draft = { to: string; cc: string; bcc?: string; subject: string; html: string; inReplyTo: string | null; files?: Upload[]; /** Akun pengirim bila bukan akun yang sedang dipilih. */ account?: string;
  /** Kunci draft lokal. */ id?: string; /** Sudah ada di daftar draft lokal. */ saved?: boolean; /** Lampiran yang dulu tidak muat disimpan. */ missingFiles?: string[] }
  & Partial<Pick<Outgoing, "identityId" | "holdSeconds" | "sendAt" | "requestReceipt" | "priority" | "replyTo" | "protect">>;

export const emptyDraft: Draft = { to: "", cc: "", subject: "", html: "", inReplyTo: null };

const MAX_ATTACH = 20 * 1024 * 1024;
const MAX_IMAGE = 2 * 1024 * 1024;
/** Tunda kirim (detik) selama pengguna belum memilih sendiri. */
export const DEFAULT_HOLD = 10;
const HOLDS: { value: number; text: string }[] = [
  { value: 0, text: "Langsung" },
  { value: 10, text: "10 detik" },
  { value: 20, text: "20 detik" },
  { value: 30, text: "30 detik" },
  { value: 60, text: "60 detik" },
];

export const escapeHtml = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

export function Composer({ draft, backend, addresses, onClose, onHeld, onScheduled, library = EMPTY_LIBRARY, onKeys, keysOpen }: { draft: Draft; backend: Backend; addresses: string[]; onClose: () => void; onHeld?: (id: number, subject: string, until: number) => void; onScheduled?: (id: number, at: string) => void; library?: SignatureLibrary; /** Buka Pengaturan di bagian Enkripsi. */ onKeys?: () => void; /** Pengaturan sedang terbuka; setelah ditutup, kunci diperiksa lagi. */ keysOpen?: boolean }) {
  const signatures = library.list;
  const kind: "new" | "reply" = draft.inReplyTo || /^fwd?:/i.test(draft.subject) ? "reply" : "new";
  const [to, setTo] = useState(draft.to);
  const [cc, setCc] = useState(draft.cc);
  const [bcc, setBcc] = useState(draft.bcc ?? "");
  const [showCc, setShowCc] = useState(!!draft.cc || !!draft.bcc);
  const [subject, setSubject] = useState(draft.subject);
  const [files, setFiles] = useState<Upload[]>(draft.files ?? []);
  const [size, setSize] = useState(() => (draft.files ?? []).reduce((n, f) => n + Math.floor((f.data.length * 3) / 4), 0));
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  /** Berkas yang masih dibaca: dikirim sekarang berarti berangkat tanpa lampirannya. */
  const [reading, setReading] = useState(0);
  const [min, setMin] = useState(false);
  const [big, setBig] = useState(false);
  const [link, setLink] = useState<string | null>(null);
  const [panel, setPanel] = useState<"template" | "schedule" | null>(null);
  const [sendAt, setSendAt] = useState<string | null>(draft.sendAt ?? null);
  const [identities, setIdentities] = useState<Identity[]>([]);
  const [fromId, setFromId] = useState<string>(draft.identityId ?? "");
  const [hold, setHold] = useState(draft.holdSeconds ?? DEFAULT_HOLD);
  const [receipt, setReceipt] = useState(!!draft.requestReceipt);
  const [priority, setPriority] = useState(draft.priority || "normal");
  const [replyTo, setReplyTo] = useState(draft.replyTo ?? "");
  const [showReplyTo, setShowReplyTo] = useState(!!draft.replyTo);
  const [showOpts, setShowOpts] = useState(!!draft.requestReceipt || draft.priority === "high");
  const [choices, setChoices] = useState<CryptChoice[]>([]);
  /** Kunci baru disimpan dari jendela ini: periksa lagi. */
  const [keysSaved, setKeysSaved] = useState(0);
  const [lookup, setLookup] = useState(false);
  /** Alamat yang masih diketik di Kepada dan Cc: domainnya belum boleh ditanya. */
  const [typing, setTyping] = useState({ to: "", cc: "" });
  const [method, setMethod] = useState<CryptMethod>(draft.protect?.method ?? "pgp");
  const [sign, setSign] = useState(!!draft.protect?.sign);
  const [encrypt, setEncrypt] = useState(!!draft.protect?.encrypt);
  /** Pilihan pengguna atau draft tidak ditimpa setelan bawaan. */
  const cryptPicked = useRef(!!draft.protect);
  /** Yang perlu ditanyakan sebelum kirim. Selama ini tampil, Kirim berarti tetap kirim. */
  const [ask, setAsk] = useState<{ attachment: boolean; subject: boolean } | null>(null);
  const [dropping, setDropping] = useState(false);
  useEffect(() => setAsk(null), [subject, files.length]);
  const [images, setImages] = useState<Upload[]>([]);
  const editor = useRef<HTMLDivElement>(null);
  const range = useRef<Range | null>(null);
  const body = useRef(draft.html);

  const text = useRef("");
  const [draftId] = useState(() => draft.id ?? newDraftId());
  const [stored, setStored] = useState<SaveResult>("ok");
  const [firstFiles] = useState(files);
  /** Isi email sudah disentuh pengguna. */
  const typed = useRef(false);
  /** Terkirim atau dibuang: jangan disimpan lagi. */
  const done = useRef(false);

  const cryptTouched = useRef(false);
  const protect = sign || encrypt ? { method, sign, encrypt } : undefined;
  const edited = () => typed.current || to !== draft.to || cc !== draft.cc || bcc !== (draft.bcc ?? "") || subject !== draft.subject
    || files !== firstFiles || replyTo !== (draft.replyTo ?? "") || receipt !== !!draft.requestReceipt || priority !== (draft.priority || "normal")
    || sendAt !== (draft.sendAt ?? null) || cryptTouched.current;
  /** Jendela yang belum diisi apa pun tidak meninggalkan draft kosong. */
  const save = () => {
    if (done.current || (!draft.saved && !edited())) return;
    setStored(saveDraft(backend.account, draftId, {
      to, cc, bcc, subject, html: body.current, inReplyTo: draft.inReplyTo, files,
      identityId: fromId || null, sendAt, requestReceipt: receipt, priority, replyTo, holdSeconds: holdPicked.current ? hold : undefined, protect, missingFiles: draft.missingFiles,
    }));
  };
  // Draft terenkripsi disegel sesaat setelah disimpan, jadi kegagalannya menyusul.
  useEffect(() => onDraftsChanged((id) => { if (id === draftId) setStored(draftResult(backend.account, draftId)); }), [backend, draftId]);
  const holdPicked = useRef(draft.holdSeconds !== undefined);
  const readBody = () => { body.current = editor.current!.innerHTML; text.current = editor.current!.innerText ?? ""; };
  // Dipakai juga oleh kode yang selesai belakangan, jadi isian lain harus yang terbaru.
  const latestSave = useRef(save);
  latestSave.current = save;
  const touched = () => { typed.current = true; readBody(); latestSave.current(); };
  const discard = () => { done.current = true; dropDraft(backend, draftId); onClose(); };

  // Jendela bisa hilang karena ditutup, diganti email lain, atau pindah akun: semuanya lewat sini.
  const leave = useRef(() => {});
  leave.current = () => {
    if (done.current || (!draft.saved && !edited())) return;
    save();
    // Draft email terenkripsi hanya ada di komputer ini: di server isinya akan terbaca.
    if (encrypt) { void dropServerCopy(backend, draftId); return; }
    if (edited() || !serverIdOf(backend.account, draftId)) {
      void pushDraft(backend, draftId, { to, cc, bcc, subject, html: body.current, text: text.current, attachments: files });
    }
  };
  useEffect(() => () => leave.current(), []);

  useEffect(() => {
    if (editor.current) {
      editor.current.innerHTML = draft.html;
      text.current = editor.current.innerText ?? "";
      if (draft.to) editor.current.focus();
    }
  }, [draft]);
  useEffect(() => { save(); }, [to, cc, bcc, subject, files, fromId, receipt, priority, replyTo, hold, sendAt, sign, encrypt, method]);

  useEffect(() => {
    if (!backend.cryptCheck) return;
    let live = true;
    const wait = setTimeout(() => {
      backend.cryptCheck!(fromId || null, `${to},${cc}`).then((list) => { if (live) setChoices(list); }).catch(() => {});
    }, 250);
    return () => { live = false; clearTimeout(wait); };
  }, [backend, fromId, to, cc, keysOpen, keysSaved]);
  useEffect(() => {
    if (backend.cryptLookup && !keysOpen) backend.settings().then((s) => setLookup(s.keyLookup === "1")).catch(() => {});
  }, [backend, keysOpen]);
  const usable = choices.filter((c) => c.canSign || c.canEncrypt);
  const choice = choices.find((c) => c.method === method);
  /** Enkripsi diminta tetapi kuncinya belum lengkap. */
  const noKeys = encrypt && !!choice && (!choice.canEncrypt || choice.missing.length > 0);
  const unfinished = [typing.to, typing.cc].map((a) => parseAddress(a).email.toLowerCase());
  const toFind = (choice?.missing ?? []).filter((a) => !unfinished.includes(a));
  const missingFiles = (draft.missingFiles ?? []).filter((n) => !files.some((f) => f.name === n));
  const [stopped, setStopped] = useState(false);
  useEffect(() => { if (!noKeys) setStopped(false); }, [noKeys]);
  useEffect(() => {
    // Cara yang kuncinya ada; selama belum dipilih sendiri, yang bisa dipakai ke semua penerima didahulukan.
    if (cryptPicked.current || usable.length === 0) return;
    const best = usable.find((c) => c.canEncrypt && c.missing.length === 0) ?? usable[0];
    if (best.method !== method) setMethod(best.method);
  }, [choices]);

  useEffect(() => {
    backend.identities().then((list) => {
      setIdentities(list);
      if (list.length > 0) setFromId((old) => (list.some((i) => i.id === old) ? old : list[0].id));
      // Identitas pengirim punya pilihan tanda tangan sendiri: pakai itu, bukan pilihan umum.
      const first = list.find((i) => i.id === draft.identityId) ?? list[0];
      if (first && library.byIdentity?.[first.id] && !draft.saved && !typed.current) gantiBlok(signatureBlock(signatureFor(library, kind, first.id)));
    }).catch(() => {});
    backend.settings().then((s) => {
      const detik = Number(s.holdSeconds ?? DEFAULT_HOLD);
      if (draft.holdSeconds === undefined && !Number.isNaN(detik)) setHold(detik);
      if (s.signAlways === "1" && !draft.saved && !cryptPicked.current) setSign(true);
    }).catch(() => {});
  }, [backend]);

  /** Ganti blok tanda tangan saja, teks yang sudah diketik tidak disentuh. */
  function gantiBlok(html: string) {
    const el = editor.current;
    if (!el) return;
    const blok = el.querySelector("[data-signature]");
    if (!html) { blok?.remove(); readBody(); latestSave.current(); return; }
    if (blok) blok.outerHTML = html;
    else {
      const quote = quoteStart(el);
      if (quote) quote.insertAdjacentHTML("beforebegin", `${html}<p><br></p>`);
      else el.insertAdjacentHTML("beforeend", `<p><br></p>${html}`);
    }
    readBody();
    latestSave.current();
  }
  /** Tanda tangan teks dari identitas server (akun lama tanpa kumpulan tanda tangan). */
  function pasangTandaTangan(teks: string) {
    gantiBlok(teks.trim() ? `<div data-signature>--<br>${escapeHtml(teks.trim()).replace(/\n/g, "<br>")}</div>` : "");
  }

  const format = (cmd: string, value?: string) => { editor.current?.focus(); document.execCommand(cmd, false, value); touched(); };

  /** Letak kursor sebelum panel mengambil fokus. */
  const cursor = useRef<Range | null>(null);
  function togglePanel(next: "template" | "schedule") {
    const s = window.getSelection();
    if (s && s.rangeCount && editor.current?.contains(s.anchorNode)) cursor.current = s.getRangeAt(0).cloneRange();
    setPanel(panel === next ? null : next);
  }
  function putTemplate(html: string) {
    if (!editor.current) return;
    insertTemplate(editor.current, html, cursor.current);
    cursor.current = null;
    setPanel(null);
    editor.current.focus();
    touched();
  }

  function applyLink() {
    const url = linkUrl(link ?? "");
    if (!url && link?.trim()) { setError(t("Alamat tautan ini belum benar.")); return; }
    setLink(null);
    setError("");
    if (!url || !range.current) return;
    const sel = window.getSelection()!;
    editor.current?.focus();
    sel.removeAllRanges();
    sel.addRange(range.current);
    format(range.current.collapsed ? "insertHTML" : "createLink", range.current.collapsed ? `<a href="${escapeHtml(url).replace(/"/g, "&quot;")}">${escapeHtml(url)}</a>` : url);
  }

  async function attach(list: File[]) {
    if (!list.length) return;
    const extra = list.reduce((n, f) => n + f.size, 0);
    if (size + extra > MAX_ATTACH) { setError(t("Total lampiran maksimal 20 MB.")); return; }
    const added: Upload[] = [];
    setReading((n) => n + 1);
    try {
      for (const f of list) added.push({ name: f.name, mime: f.type || "application/octet-stream", data: await readBase64(f) });
    } catch {
      setError(t("Berkas tidak bisa dibaca. Folder tidak bisa dilampirkan, jadikan zip dulu."));
      return;
    } finally {
      setReading((n) => n - 1);
    }
    setError("");
    setSize((n) => n + extra);
    setFiles((old) => [...old, ...added]);
  }

  async function send() {
    if (busy || reading) return;
    const wrong = wrongAddresses(to, cc, bcc, replyTo);
    if (wrong.length) { setError(t("Alamat ini belum benar: {names}", { names: wrong.join(", ") })); return; }
    // Penjelasannya sudah tampil di atas tombol, jadi cukup ditegaskan.
    if (noKeys) { setError(""); setStopped(true); return; }
    if (sendAt && Date.parse(sendAt) <= Date.now()) { setError(t("Waktu kirim sudah lewat. Pilih waktu lain.")); setPanel("schedule"); return; }
    const doubt = {
      attachment: files.length === 0 && images.length === 0 && mentionsAttachment(editor.current?.innerText ?? ""),
      subject: !subject.trim(),
    };
    if (!ask && (doubt.attachment || doubt.subject)) { setAsk(doubt); return; }
    setBusy(true);
    setError("");
    setAsk(null);
    try {
      const pecah = extractCidImages(editor.current?.innerHTML ?? "");
      const until = Date.now() + hold * 1000;
      const id = await backend.send({
        to, cc, bcc, subject,
        html: pecah.html,
        text: editor.current?.innerText ?? "",
        inReplyTo: draft.inReplyTo,
        // Gambar tempelan dan logo tanda tangan dikirim sebagai lampiran inline (cid).
        attachments: [
          ...files,
          ...images.filter((i) => pecah.images.some((p) => p.cid === i.cid)),
          ...pecah.images.filter((p) => !images.some((i) => i.cid === p.cid))
            .map((p, n) => ({ name: `gambar-${n + 1}.${p.mime.split("/")[1]}`, mime: p.mime, data: p.data, cid: p.cid })),
        ],
        identityId: fromId || null,
        holdSeconds: hold,
        sendAt,
        requestReceipt: receipt,
        priority,
        replyTo,
        protect: protect ?? null,
      });
      if (sendAt) onScheduled?.(id, sendAt);
      else if (hold > 0) onHeld?.(id, subject, until);
      discard();
    } catch (e) {
      setBusy(false);
      // Kunci hilang setelah pemeriksaan terakhir: periksa lagi, penjelasannya tampil bersama tombolnya.
      const now = encrypt ? await backend.cryptCheck?.(fromId || null, `${to},${cc}`).catch(() => null) : null;
      if (now) setChoices(now);
      const c = now?.find((x) => x.method === method);
      if (c && (!c.canEncrypt || c.missing.length > 0)) setStopped(true);
      else setError(String(e));
    }
  }

  function toggleEncrypt() {
    cryptPicked.current = true;
    cryptTouched.current = true;
    setError("");
    setEncrypt(!encrypt);
    if (!encrypt && choice?.canSign) setSign(true);
  }

  return (
    <div className={`composer ${min ? "min" : ""} ${big ? "big" : ""}`} role="dialog" aria-label={t("Email baru")}
      onDragOver={(e) => { if (e.dataTransfer.types.includes("Files")) { e.preventDefault(); setDropping(true); } }}
      onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDropping(false); }}
      onDrop={(e) => {
        // Hanya berkas yang diterima; HTML seret tidak melewati sanitasi.
        e.preventDefault();
        setDropping(false);
        void attach(Array.from(e.dataTransfer.files));
      }}
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && e.key === "Enter") send();
        // Esc menutup yang paling atas dulu: menu, saran alamat, lalu jendelanya (draft tersimpan).
        if (e.key === "Escape" && !e.defaultPrevented) {
          if (panel) setPanel(null);
          else if (!e.currentTarget.querySelector(".suggest")) onClose();
        }
      }}>
      {dropping && <div className="composer-drop"><IconPaperclip size={20} />{t("Lepas untuk melampirkan")}</div>}
      <div className="composer-head">
        <b>{t("Email baru")}<small>{t("dari {account}", { account: backend.account })}</small></b>
        <button className="icon-btn" aria-label={t("Kecilkan")} onClick={() => setMin(!min)}><IconMinus size={16} /></button>
        <button className="icon-btn" aria-label={t("Perbesar")} onClick={() => { setBig(!big); setMin(false); }}><IconMaximize size={15} /></button>
        <button className="icon-btn" aria-label={t("Tutup, draft disimpan")} title={t("Tutup, draft disimpan")} onClick={onClose}><IconX size={16} /></button>
      </div>
      <Recipients id="to" locked={encrypt ? choice?.missing : undefined} label={t("Kepada")} value={to} onChange={(v, now) => { setTo(v); setTyping((old) => ({ ...old, to: now })); }} addresses={addresses} autoFocus={!draft.to}
        extra={!showCc && <button className="cc" onClick={() => setShowCc(true)}>{t("Cc Bcc")}</button>} />
      {showCc && <>
        <Recipients id="cc" locked={encrypt ? choice?.missing : undefined} label={t("Cc")} value={cc} onChange={(v, now) => { setCc(v); setTyping((old) => ({ ...old, cc: now })); }} addresses={addresses} />
        <Recipients id="bcc" label={t("Bcc")} value={bcc} onChange={setBcc} addresses={addresses} />
      </>}
      <div className="field"><label htmlFor="subj">{t("Subjek")}</label><input id="subj" value={subject} onChange={(e) => setSubject(e.target.value)} /></div>
      <div ref={editor} className="editor" contentEditable role="textbox" aria-multiline="true" aria-label={t("Isi email")}
        onInput={touched}
        onPaste={(e) => {
          const gambar = Array.from(e.clipboardData.items).find((i) => i.type.startsWith("image/"));
          if (gambar) {
            e.preventDefault();
            const berkas = gambar.getAsFile();
            if (!berkas) return;
            if (berkas.size > MAX_IMAGE) { setError(t("Gambar paling besar 2 MB.")); return; }
            if (size + berkas.size > MAX_ATTACH) { setError(t("Total lampiran maksimal 20 MB.")); return; }
            setReading((n) => n + 1);
            void readBase64(berkas).then((data) => {
              const cid = `img-${Date.now()}`;
              document.execCommand("insertHTML", false, `<img data-cid="${cid}" src="data:${berkas.type};base64,${data}">`);
              touched();
              setImages((old) => [...old, { name: `gambar-${old.length + 1}.png`, mime: berkas.type, data, cid }]);
              setSize((n) => n + berkas.size);
            }).finally(() => setReading((n) => n - 1));
            return;
          }
          e.preventDefault();
          document.execCommand("insertText", false, e.clipboardData.getData("text/plain"));
        }} />
      {files.length > 0 && (
        <div className="files">
          {files.map((f, i) => (
            <span key={i}>{f.name}<button aria-label={t("Hapus {name}", { name: f.name })} onClick={() => { setSize(size - Math.floor((f.data.length * 3) / 4)); setFiles(files.filter((_, j) => j !== i)); }}><IconX size={12} /></button></span>
          ))}
        </div>
      )}
      {link !== null && (
        <form className="linkbar" onSubmit={(e) => { e.preventDefault(); applyLink(); }}>
          <input autoFocus placeholder={t("https://")} value={link} onChange={(e) => setLink(e.target.value)} aria-label={t("Alamat tautan")} />
          <button type="submit" className="tool primary">{t("Sisipkan")}</button>
        </form>
      )}
      {panel === "template" && (
        <TemplateMenu backend={backend} onInsert={putTemplate} currentBody={() => templateBody(editor.current!)} onClose={() => setPanel(null)} />
      )}
      {panel === "schedule" && <ScheduleMenu value={sendAt} onPick={(at) => { setSendAt(at); setError(""); setPanel(null); }} onClose={() => setPanel(null)} />}
      {sendAt && (
        <div className="composer-confirm" role="status">
          <span>{t("Dikirim {time}. Lettra yang mengirimnya, jadi Lettra harus terbuka saat itu. Kalau tertutup, email dikirim begitu Lettra dibuka lagi.", { time: scheduleLabel(sendAt) })}</span>
        </div>
      )}
      {encrypt && choice && (
        <div key={stopped ? "stop" : "info"} className={`composer-confirm ${noKeys ? "nokeys" : ""} ${stopped && noKeys ? "stop" : ""}`} role={stopped && noKeys ? "alert" : "status"}>
          <span>{!choice.canEncrypt ? t("Anda belum punya kunci {method} untuk alamat pengirim ini.", { method: methodName(method) })
            : choice.missing.length ? t("Belum ada kunci {method} untuk {names}, jadi belum bisa dienkripsi.", { method: methodName(method), names: choice.missing.join(", ") })
            : choice.postQuantum ? t("Isi dan lampiran dienkripsi dengan {method} dan perlindungan post-quantum. Subjeknya tetap terbaca di jalan.", { method: methodName(method) })
            : t("Isi dan lampiran dienkripsi dengan {method}. Subjeknya tetap terbaca di jalan.", { method: methodName(method) })}</span>
          {noKeys && onKeys && <button className="btn-line" onClick={onKeys}>{t("Buka Pengaturan Enkripsi")}</button>}
          {noKeys && <button className="btn-line" onClick={toggleEncrypt}>{t("Matikan enkripsi")}</button>}
        </div>
      )}
      {encrypt && lookup && method === "pgp" && choice?.canEncrypt && toFind.length > 0 && <KeyLookup backend={backend} missing={toFind} onSaved={() => setKeysSaved((n) => n + 1)} />}
      {!encrypt && draft.protect?.encrypt && (
        <div className="composer-confirm" role="alert"><span>{t("Email yang Anda kutip tadinya dienkripsi. Kalau dikirim begini, isinya bisa dibaca di jalan.")}</span></div>
      )}
      {(showOpts || identities.length > 1 || signatures.length > 1 || images.length > 0) && <div className="composer-options">
        {identities.length > 1 && (
          <label className="opt">{t("Dari")}
            <select value={fromId} aria-label={t("Dari")}
              onChange={(e) => {
                setFromId(e.target.value);
                const next = identities.find((i) => i.id === e.target.value);
                if (signatures.length) gantiBlok(signatureBlock(signatureFor(library, kind, e.target.value)));
                else pasangTandaTangan(next?.textSignature ?? "");
              }}>
              {identities.map((i) => <option key={i.id} value={i.id}>{i.name} &lt;{i.email}&gt;</option>)}
            </select>
          </label>
        )}
                {signatures.length > 1 && (
          <label className="opt">{t("Tanda tangan")}
            <select aria-label={t("Tanda tangan")} defaultValue="" onChange={(e) => {
              gantiBlok(signatureBlock(signatures.find((y) => y.id === e.target.value) ?? null));
            }}>
              <option value="" disabled>{t("Ganti…")}</option>
              <option value="none">{t("Tanpa tanda tangan")}</option>
              {signatures.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
            </select>
          </label>
        )}
        {showOpts && <>
        <label className="opt">{t("Tunda kirim")}
          <select value={hold} aria-label={t("Tunda kirim")} onChange={(e) => { holdPicked.current = true; setHold(Number(e.target.value)); }}>
            {HOLDS.map((h) => <option key={h.value} value={h.value}>{t(h.text)}</option>)}
          </select>
        </label>
        <label className="opt check"><input type="checkbox" checked={receipt} onChange={(e) => setReceipt(e.target.checked)} aria-label={t("Minta tanda baca")} /> {" "}{t("Minta tanda baca")}</label>
        <label className="opt check"><input type="checkbox" checked={priority === "high"} onChange={(e) => setPriority(e.target.checked ? "high" : "normal")} aria-label={t("Prioritas tinggi")} /> {" "}{t("Prioritas tinggi")}</label>
        {(sign || choice?.canSign) && <label className="opt check"><input type="checkbox" checked={sign} onChange={(e) => { cryptPicked.current = true; cryptTouched.current = true; setSign(e.target.checked); }} aria-label={t("Tanda tangani")} /> {" "}{t("Tanda tangani")}</label>}
        {usable.length > 1 && (
          <label className="opt">{t("Cara")}
            <select value={method} aria-label={t("Cara enkripsi dan tanda tangan")} onChange={(e) => { cryptPicked.current = true; cryptTouched.current = true; setMethod(e.target.value as CryptMethod); }}>
              {usable.map((c) => <option key={c.method} value={c.method}>{methodName(c.method)}</option>)}
            </select>
          </label>
        )}
        {!showReplyTo && <button type="button" className="link" onClick={() => setShowReplyTo(true)}>{t("Balas ke")}</button>}
        </>}
        {images.length > 0 && <span className="note">{t("{n} gambar ditempel ·", { n: images.length })}{" "}{fileSizeLabel(images.reduce((n, i) => n + Math.floor((i.data.length * 3) / 4), 0))}</span>}
      </div>}
      {showReplyTo && (
        <div className="field">
          <label htmlFor="reply-to">{t("Balas ke")}</label>
          <input id="reply-to" value={replyTo} onChange={(e) => setReplyTo(e.target.value)} placeholder={t("nama@contoh.test")} />
        </div>
      )}
      {ask && (
        <div className="composer-confirm" role="alert">
          <span>{ask.subject && t("Subjeknya masih kosong.")}{ask.subject && ask.attachment && " "}{ask.attachment && t("Anda menyebut lampiran tapi belum melampirkan berkas.")}</span>
          <button className="btn-line" onClick={() => void send()}>{ask.subject && ask.attachment ? t("Tetap kirim") : ask.subject ? t("Kirim tanpa subjek") : t("Kirim tanpa lampiran")}</button>
          <button className="btn-line" onClick={() => setAsk(null)}>{t("Kembali")}</button>
        </div>
      )}
      {missingFiles.length > 0 && <p className="note composer-error" role="status">{t("Lampiran ini tidak ikut tersimpan, lampirkan lagi: {names}", { names: missingFiles.join(", ") })}</p>}
      {stored === "noFiles" && <p className="note composer-error" role="status">{t("Lampiran terlalu besar untuk disimpan bersama draft. Kalau Lettra ditutup sebelum email ini dikirim, lampirkan lagi.")}</p>}
      {stored === "memory" && <p className="error composer-error" role="alert">{t("Penyimpanan penuh, jadi draft ini belum tersimpan di komputer. Kirim emailnya atau buang draft lain sebelum menutup Lettra.")}</p>}
      {error && <p className="error composer-error" role="alert">{error}</p>}
      <div className="composer-foot">
        <button className="send" onClick={send} disabled={busy || reading > 0} title={modKey("Enter")}>{sendAt ? t("Jadwalkan") : t("Kirim")}{" "}<IconSend size={15} /></button>
        <button className="icon-btn" aria-label={t("Tebal")} onMouseDown={(e) => e.preventDefault()} onClick={() => format("bold")}><IconBold size={17} /></button>
        <button className="icon-btn" aria-label={t("Miring")} onMouseDown={(e) => e.preventDefault()} onClick={() => format("italic")}><IconItalic size={17} /></button>
        <button className="icon-btn" aria-label={t("Daftar")} onMouseDown={(e) => e.preventDefault()} onClick={() => format("insertUnorderedList")}><IconList size={17} /></button>
        <button className="icon-btn" aria-label={t("Tautan")} onMouseDown={(e) => e.preventDefault()} onClick={() => {
          const s = window.getSelection();
          range.current = s && s.rangeCount && editor.current?.contains(s.anchorNode) ? s.getRangeAt(0).cloneRange() : null;
          if (range.current) setLink("");
        }}><IconLink size={17} /></button>
        <label className="icon-btn" aria-label={t("Lampirkan berkas")} title={t("Lampirkan berkas")}>
          <IconPaperclip size={17} /><input type="file" multiple hidden onChange={(e) => { void attach(Array.from(e.target.files ?? [])); e.target.value = ""; }} />
        </label>
        <button className={`icon-btn ${panel === "schedule" || sendAt ? "on" : ""}`} aria-label={t("Jadwalkan kirim")} title={t("Jadwalkan kirim")} aria-expanded={panel === "schedule"}
          onClick={() => togglePanel("schedule")}><IconClock size={17} /></button>
        <button className={`icon-btn ${panel === "template" ? "on" : ""}`} aria-label={t("Template")} title={t("Template")} aria-expanded={panel === "template"}
          onMouseDown={(e) => e.preventDefault()} onClick={() => togglePanel("template")}><IconTemplate size={17} /></button>
        {(encrypt || usable.length > 0) && (
          <button className={`icon-btn ${encrypt ? "on" : ""}`} aria-label={t("Enkripsi email ini")} title={encrypt ? t("Dienkripsi") : t("Enkripsi email ini")} aria-pressed={encrypt} onClick={toggleEncrypt}>
            {encrypt ? <IconLock size={17} /> : <IconLockOpen size={17} />}</button>
        )}
        <button className={`icon-btn ${showOpts ? "on" : ""}`} aria-label={t("Opsi kirim")} title={t("Opsi kirim")} aria-expanded={showOpts} onClick={() => setShowOpts(!showOpts)}><IconDots size={17} /></button>
        <span className="grow" />
        <button className="icon-btn" aria-label={t("Buang draft")} title={t("Buang draft")} onClick={discard}><IconTrash size={17} /></button>
      </div>
    </div>
  );
}
