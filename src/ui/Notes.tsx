import type { ReactNode } from "react";
import { Fragment, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import {
  IconArrowLeft, IconBold, IconDots, IconDownload, IconExternalLink, IconHeading, IconItalic, IconLink, IconList, IconListCheck, IconListNumbers,
  IconLock, IconNotes, IconPaperclip, IconPhoto, IconPin, IconPinFilled, IconPlus, IconSearch, IconStrikethrough, IconTag, IconTrash, IconUnderline, IconUnlink, IconX,
} from "@tabler/icons-react";
import type { Note, NoteFile, NotesApi } from "../data/pim";
import { locale, t } from "../i18n";
import { errorText } from "../locales/errors";
import { fileToBase64 } from "./Contacts";
import { escapeHtml } from "./Composer";
import { ImagePreview } from "./ImagePreview";
import { formatBytes, shortTime } from "./format";
import { assessLink } from "./linkSafety";
import {
  NOTE_MAX_BYTES, checklistEnter, checklistItem, checklistToBullets, cleanPaste, decorateChecklists, editorToHtml, ensureLine, htmlToEditor, htmlToText,
  insertCleanHtml, isEmptyHtml, newCid, previewLine, toggleChecklist, toggleItem, usedCids,
} from "./noteEditor";
import "./notes.css";

const SAVE_DELAY = 1500;
const INLINE_TYPES = /^image\/(png|jpeg|gif|webp)$/i;

type View = { kind: "all" } | { kind: "pinned" } | { kind: "label"; name: string };

/** Satu catatan yang sedang dibuka atau belum selesai disimpan. */
type Session = {
  key: string;
  uid: string | null;
  html: string;
  labels: string[];
  pinned: boolean;
  readOnly: boolean;
  attachments: NoteFile[];
  inline: Map<string, NoteFile>;
  /** Versi server terakhir yang diketahui. */
  server: Note | null;
  rev: number;
  savedRev: number;
  timer?: ReturnType<typeof setTimeout>;
  running: Promise<void> | null;
  again: boolean;
  error: string;
  notice: string;
  loading: boolean;
  loadError: string;
  deleted: boolean;
  /** Penghapusan sedang berjalan: simpanan ditahan. */
  removing: boolean;
  remoteChanged: boolean;
  /** Naik saat isi editor harus digambar ulang dari html. */
  epoch: number;
  open: boolean;
  /** Dipasang editor selama catatan ini tampil. */
  read?: () => string;
  insert?: (html: string) => void;
  focused?: () => boolean;
};

const byName = (a: string, b: string) => a.localeCompare(b, locale());
const dirty = (s: Session) => s.rev !== s.savedRev;
const second = (iso: string) => Math.floor(new Date(iso).getTime() / 1000) || 0;
const signature = (n: Note) => JSON.stringify([n.html, [...n.labels].sort(), n.pinned, n.files.map((f) => [f.name, f.size])]);
const withoutData = (n: Note): Note => ({ ...n, files: n.files.map((f) => ({ ...f, data: null })) });

/**
 * Daftar catatan dan antrean simpan, di luar komponen: catatan yang gagal disimpan
 * tetap ada walau layar Catatan ditutup lalu dibuka lagi.
 */
class NoteStore {
  list: Note[] | null = null;
  listError = "";
  extraLabels: string[] = [];
  sessions = new Set<Session>();
  private listeners = new Set<() => void>();
  private generation = 0;
  private request = 0;
  private counter = 0;

  constructor(public api: NotesApi, private account = "") {
    try {
      const v: unknown = JSON.parse(localStorage.getItem(this.labelsKey()) ?? "[]");
      if (account && Array.isArray(v)) this.extraLabels = v.filter((x): x is string => typeof x === "string" && x !== "");
    } catch { /* penyimpanan tidak tersedia */ }
  }

  private labelsKey() {
    return `lettra.noteLabels:${this.account}`;
  }

  /** Label baru yang belum dipakai catatan hanya ada di perangkat ini, dipisah per akun. */
  private setExtraLabels(next: string[]) {
    this.extraLabels = next;
    if (!this.account) return;
    try { localStorage.setItem(this.labelsKey(), JSON.stringify(next)); } catch { /* penyimpanan tidak tersedia */ }
  }

  subscribe(fn: () => void) {
    this.listeners.add(fn);
    return () => { this.listeners.delete(fn); };
  }

  notify() {
    for (const fn of this.listeners) fn();
  }

  async reload(): Promise<void> {
    const request = ++this.request;
    const generation = this.generation;
    try {
      const list = await this.api.notes();
      if (request !== this.request) return;
      // Ada simpanan atau hapusan selama menunggu: daftar ini sudah basi.
      if (generation !== this.generation) return this.reload();
      this.list = list;
      this.listError = "";
      for (const s of [...this.sessions]) this.compare(s);
    } catch (e) {
      if (request !== this.request) return;
      this.listError = errorText(e);
    }
    this.notify();
  }

  /** Bandingkan catatan terbuka dengan daftar terbaru dari server. */
  private compare(s: Session) {
    if (!s.uid || !s.server || s.loading || s.running || s.deleted || s.removing) return;
    const now = this.list?.find((n) => n.uid === s.uid);
    if (!now) {
      if (!s.focused?.() && !dirty(s)) { s.deleted = true; this.sessions.delete(s); }
      return;
    }
    if (second(now.updated) < second(s.server.updated)) return;
    // Isinya sama, waktunya baru (mis. nama label diganti): simpanan berikutnya harus memakai waktu yang baru.
    if (signature(now) === signature(s.server)) { s.server = withoutData(now); return; }
    // Ketikan yang belum tersimpan tidak disimpan diam-diam di atas versi yang lebih baru.
    if (dirty(s)) { s.remoteChanged = true; clearTimeout(s.timer); }
    else if (s.focused?.()) s.remoteChanged = true;
    else void this.fetch(s);
  }

  create(labels: string[], pinned: boolean): Session {
    const s = this.session(null);
    s.labels = labels;
    s.pinned = pinned;
    this.sessions.add(s);
    return s;
  }

  open(uid: string): Session {
    for (const s of this.sessions) if (s.uid === uid && !s.deleted) return s;
    const s = this.session(uid);
    s.loading = true;
    this.sessions.add(s);
    void this.fetch(s);
    return s;
  }

  private session(uid: string | null): Session {
    return {
      key: `n${++this.counter}`, uid, html: "", labels: [], pinned: false, readOnly: false, attachments: [], inline: new Map(), server: null,
      rev: 0, savedRev: 0, running: null, again: false, error: "", notice: "", loading: false, loadError: "", deleted: false, removing: false, remoteChanged: false, epoch: 0, open: false,
    };
  }

  /** Ambil isi lengkap. Ketikan yang terjadi selama menunggu tidak ditimpa. */
  async fetch(s: Session, force = false): Promise<void> {
    const rev = s.rev;
    s.loadError = "";
    try {
      const n = await this.api.note(s.uid!);
      if (s.deleted) return;
      if (!s.loading && !force && (s.rev !== rev || s.running || s.focused?.())) { s.remoteChanged = !dirty(s); this.notify(); return; }
      // "Muat versi terbaru" juga tidak boleh membuang ketikan yang lebih baru dari kliknya.
      if (force && s.rev !== rev) { this.notify(); return; }
      s.savedRev = s.rev;
      const used = usedCids(n.html);
      s.html = n.html;
      s.labels = [...n.labels];
      s.pinned = n.pinned;
      s.readOnly = n.readOnly;
      s.inline = new Map(n.files.filter((f) => f.cid && used.has(f.cid)).map((f) => [f.cid!, f]));
      // Gambar yang tidak dipakai di isi tampil sebagai lampiran, supaya tidak hilang saat disimpan.
      s.attachments = n.files.filter((f) => !f.cid || !used.has(f.cid));
      s.server = withoutData(n);
      s.remoteChanged = false;
      s.epoch += 1;
    } catch (e) {
      if (s.loading) s.loadError = errorText(e);
      else s.notice = errorText(e);
    }
    s.loading = false;
    this.notify();
  }

  retryLoad(s: Session) {
    s.loading = true;
    s.loadError = "";
    this.notify();
    void this.fetch(s);
  }

  change(s: Session, redraw = false) {
    if (s.readOnly || s.deleted) return;
    const first = !dirty(s);
    s.rev += 1;
    clearTimeout(s.timer);
    if (!s.remoteChanged) s.timer = setTimeout(() => void this.flush(s), SAVE_DELAY);
    if (first || redraw) this.notify();
  }

  /** Simpan sekarang. Simpanan satu catatan selalu berurutan, tidak pernah bersamaan. */
  flush(s: Session): Promise<void> {
    clearTimeout(s.timer);
    if (s.running) {
      s.again = true;
      return s.running;
    }
    if (!dirty(s) || s.deleted || s.removing || s.readOnly) return Promise.resolve();
    const run = this.save(s).then(() => {
      s.running = null;
      const again = s.again && !s.error && !s.remoteChanged;
      s.again = false;
      this.notify();
      if (again) return this.flush(s);
      if (!s.open && !dirty(s)) this.sessions.delete(s);
    });
    s.running = run;
    this.notify();
    return run;
  }

  private async save(s: Session): Promise<void> {
    const rev = s.rev;
    const html = s.read ? s.read() : s.html;
    s.html = html;
    // Catatan baru yang masih kosong tidak disimpan.
    if (!s.uid && isEmptyHtml(html) && !s.attachments.length) { s.savedRev = rev; s.error = ""; return; }
    const used = usedCids(html);
    try {
      const saved = await this.api.saveNote({
        uid: s.uid, base: s.uid ? s.server?.updated ?? null : null, html, labels: [...s.labels], pinned: s.pinned,
        files: [...[...s.inline.values()].filter((f) => used.has(f.cid!)), ...s.attachments],
      });
      s.uid = saved.uid;
      s.server = withoutData(saved);
      s.savedRev = rev;
      s.error = "";
      s.remoteChanged = false;
      this.generation += 1;
      this.list = [s.server, ...(this.list ?? []).filter((n) => n.uid !== saved.uid)];
    } catch (e) {
      const raw = typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
      if (raw.startsWith("Catatan ini sudah diubah di perangkat lain")) {
        // Ketikan tetap ada; pengguna memilih versi mana yang dipakai.
        s.remoteChanged = true;
        s.error = "";
      } else if (raw === "Catatan tidak ditemukan" && s.uid) {
        // Dihapus di perangkat lain: ketikan disimpan sebagai catatan baru.
        s.uid = null;
        s.server = null;
        s.notice = t("Catatan ini sudah dihapus di perangkat lain. Isinya disimpan sebagai catatan baru.");
        s.again = true;
      } else s.error = errorText(e);
    }
  }

  /** Pertahankan ketikan: ambil versi server terbaru sebagai dasar, lalu simpan ulang. */
  async keepMine(s: Session): Promise<void> {
    try {
      const n = await this.api.note(s.uid!);
      s.server = withoutData(n);
    } catch (e) {
      if (errorText(e) !== errorText("Catatan tidak ditemukan")) { s.notice = errorText(e); this.notify(); return; }
      s.uid = null;
      s.server = null;
    }
    s.remoteChanged = false;
    await this.flush(s);
  }

  enter(s: Session) {
    s.open = true;
    if (!s.deleted) this.sessions.add(s);
  }

  leave(s: Session) {
    s.open = false;
    s.notice = "";
    if (dirty(s)) void this.flush(s);
    else if (!s.running) this.sessions.delete(s);
  }

  async flushAll(): Promise<void> {
    await Promise.all([...this.sessions].map((s) => this.flush(s)));
  }

  async remove(s: Session): Promise<void> {
    s.removing = true;
    clearTimeout(s.timer);
    try {
      // Simpanan pertama yang masih jalan harus selesai dulu, baru uid-nya diketahui.
      await s.running;
      if (s.uid) await this.api.deleteNote(s.uid);
    } catch (e) {
      s.removing = false;
      if (dirty(s)) this.change(s);
      throw e;
    }
    s.deleted = true;
    this.generation += 1;
    this.sessions.delete(s);
    this.list = this.list?.filter((n) => n.uid !== s.uid) ?? null;
    this.notify();
  }

  /** Total ukuran lampiran dan gambar yang masih dipakai. */
  private size(s: Session): number {
    const used = usedCids(s.read ? s.read() : s.html);
    return [...s.attachments, ...[...s.inline.values()].filter((f) => used.has(f.cid!))].reduce((n, f) => n + f.size, 0);
  }

  private fits(s: Session, name: string, size: number): boolean {
    if (this.size(s) + size <= NOTE_MAX_BYTES) return true;
    s.notice = t("Lampiran dan gambar satu catatan paling besar 25 MB. {name} tidak ditambahkan.", { name });
    this.notify();
    return false;
  }

  async addFiles(s: Session, files: File[], inline: boolean): Promise<void> {
    if (s.readOnly) return;
    s.notice = "";
    for (const f of files) {
      if (!this.fits(s, f.name, f.size)) continue;
      let data: string;
      try {
        data = await fileToBase64(f);
      } catch {
        s.notice = t("Berkas {name} tidak bisa dibaca", { name: f.name });
        this.notify();
        continue;
      }
      // Diperiksa lagi: berkas lain bisa masuk selama yang ini dibaca.
      if (s.deleted || !this.fits(s, f.name, f.size)) continue;
      const image = inline && INLINE_TYPES.test(f.type);
      const file: NoteFile = { name: f.name || "gambar.png", mime: f.type || "application/octet-stream", size: f.size, cid: image ? newCid() : null, data };
      if (image) this.addImage(s, file);
      else s.attachments = [...s.attachments, file];
      this.change(s, true);
      if (!s.open) void this.flush(s);
    }
  }

  private addImage(s: Session, file: NoteFile) {
    s.inline.set(file.cid!, file);
    const html = `<img data-cid="${file.cid}" alt="${escapeHtml(file.name).replace(/"/g, "&quot;")}">`;
    // Catatan sudah ditinggal selama berkas dibaca: gambar ditaruh di akhir isinya.
    if (s.insert) s.insert(html);
    else s.html += `<div>${html}</div>`;
  }

  /** Tempelan HTML: bersihkan, pisahkan gambarnya, lalu sisipkan. */
  paste(s: Session, html: string) {
    const clean = cleanPaste(html, new Set(s.inline.keys()));
    s.notice = "";
    for (const f of clean.files) {
      // Gambar yang tidak muat tidak punya data, jadi dibuang oleh penyisip.
      if (this.fits(s, f.name, f.size)) s.inline.set(f.cid!, f);
      else clean.html = clean.html.replace(new RegExp(`<img[^>]*data-cid="${f.cid}"[^>]*>`), "");
    }
    s.insert?.(clean.html);
    this.notify();
  }

  labels(): { name: string; count: number }[] {
    const count = new Map(this.extraLabels.map((l) => [l, 0]));
    for (const n of this.list ?? []) for (const l of n.labels) count.set(l, (count.get(l) ?? 0) + 1);
    for (const s of this.sessions) if (!s.deleted) for (const l of s.labels) if (!count.has(l)) count.set(l, 0);
    return [...count].map(([name, c]) => ({ name, count: c })).sort((a, b) => byName(a.name, b.name));
  }

  /** Nama label yang sudah dirapikan, atau lempar pesan kesalahannya. */
  checkLabel(name: string, except?: string): string {
    const clean = name.trim().replace(/\s+/g, " ");
    if (!clean) throw t("Nama label harus diisi");
    if (/[,\r\n]/.test(name)) throw t("Nama label tidak boleh memuat koma");
    if ([...clean].length > 50) throw t("Nama label paling banyak 50 karakter");
    if (clean !== except && this.labels().some((l) => l.name === clean)) throw t("Label ini sudah ada");
    return clean;
  }

  addLabel(name: string): string {
    const clean = this.checkLabel(name);
    this.setExtraLabels([...this.extraLabels, clean]);
    this.notify();
    return clean;
  }

  /** to kosong menghapus label; catatannya tetap ada. */
  async renameLabel(from: string, to: string): Promise<void> {
    const swap = (labels: string[]) => [...new Set(labels.map((l) => (l === from ? to : l)).filter(Boolean))];
    await this.flushAll();
    // Sesi terbuka diubah lebih dulu, supaya simpanan berikutnya tidak menghidupkan label lama.
    const touched = [...this.sessions].filter((s) => s.labels.includes(from)).map((s) => ({ s, labels: s.labels }));
    for (const { s } of touched) s.labels = swap(s.labels);
    try {
      if (this.list?.some((n) => n.labels.includes(from))) await this.api.renameNoteLabel(from, to);
    } catch (e) {
      for (const { s, labels } of touched) s.labels = labels;
      this.notify();
      throw e;
    }
    this.generation += 1;
    this.setExtraLabels(swap(this.extraLabels));
    this.list = this.list?.map((n) => ({ ...n, labels: swap(n.labels) })) ?? null;
    for (const s of this.sessions) if (s.server) s.server = { ...s.server, labels: swap(s.server.labels) };
    this.notify();
    void this.reload();
  }
}

// Kunci per akun, supaya ketikan yang gagal tersimpan tidak hilang saat ganti akun lalu kembali.
const stores = new Map<string | NotesApi, NoteStore>();
function storeFor(api: NotesApi): NoteStore {
  const account = (api as { account?: unknown }).account;
  const email = typeof account === "string" ? account : "";
  const key = email || api;
  let store = stores.get(key);
  if (!store) stores.set(key, (store = new NoteStore(api, email)));
  else store.api = api;
  return store;
}

/** Tautan dibuka di browser sistem lewat perintah yang sama dengan panel baca. */
async function openLink(url: string): Promise<void> {
  if (!/^(https?:|mailto:)/i.test(url)) return;
  if (isTauri()) await invoke("open_link", { url });
  else window.open(url, "_blank", "noopener,noreferrer");
}

function download(file: NoteFile) {
  const bytes = Uint8Array.from(atob(file.data ?? ""), (c) => c.charCodeAt(0));
  // Tipe umum, supaya berkas HTML atau SVG tidak pernah dibuka di dalam aplikasi.
  const url = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = file.name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}

export function Notes({ backend, accountNote, refresh, initialUid, empty }: { /** Isi panel kanan selama belum ada catatan dipilih. */ empty?: ReactNode; backend: NotesApi; accountNote?: string; refresh: number; initialUid?: string | null }) {
  const store = storeFor(backend);
  const [, redraw] = useReducer((n: number) => n + 1, 0);
  const [active, setActive] = useState<Session | null>(null);
  const [view, setView] = useState<View>({ kind: "all" });
  const [query, setQuery] = useState("");
  const [adding, setAdding] = useState(false);
  /** Naik hanya saat kelompok dipilih: daftar masuk dengan gerak, bukan tiap ketikan atau simpanan. */
  const [turn, setTurn] = useState(0);
  const shown = useRef(store);

  useLayoutEffect(() => store.subscribe(redraw), [store]);
  useEffect(() => { void store.reload(); }, [store, refresh]);

  useEffect(() => {
    if (shown.current === store) return;
    // Akun diganti: catatan akun lama tidak boleh tetap terbuka.
    shown.current = store;
    setActive(null);
    setView({ kind: "all" });
    setQuery("");
  }, [store]);

  useEffect(() => {
    if (initialUid) setActive(store.open(initialUid));
  }, [store, initialUid]);

  // Jendela disembunyikan atau ditutup: jangan tunggu jeda 1,5 detik.
  useEffect(() => {
    const save = () => void store.flushAll();
    const hidden = () => { if (document.visibilityState === "hidden") save(); };
    document.addEventListener("visibilitychange", hidden);
    window.addEventListener("pagehide", save);
    return () => {
      document.removeEventListener("visibilitychange", hidden);
      window.removeEventListener("pagehide", save);
    };
  }, [store]);

  const labels = store.labels();
  const list = store.list;
  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (list ?? [])
      .filter((n) => view.kind === "all" || (view.kind === "pinned" ? n.pinned : n.labels.includes(view.name)))
      .filter((n) => !q || `${n.title}\n${n.text}`.toLowerCase().includes(q))
      .sort((a, b) => Number(b.pinned) - Number(a.pinned) || new Date(b.updated).getTime() - new Date(a.updated).getTime());
  }, [list, view, query]);
  // Catatan baru yang gagal disimpan belum ada di server, tapi harus bisa dibuka lagi.
  const unsaved = [...store.sessions].filter((s) => !s.uid && s.error && !s.deleted);
  const failed = new Map([...store.sessions].filter((s) => s.uid && (s.error || (s.remoteChanged && dirty(s)))).map((s) => [s.uid!, s]));
  const current = active && !active.deleted ? active : null;

  function startNew() {
    setQuery("");
    if (current && !current.uid && !current.running && !dirty(current) && isEmptyHtml(current.read?.() ?? current.html)) {
      current.insert?.("");
      return;
    }
    setActive(store.create(view.kind === "label" ? [view.name] : [], view.kind === "pinned"));
  }

  function nav(next: View) {
    if (JSON.stringify(next) !== JSON.stringify(view)) setTurn((n) => n + 1);
    setView(next);
    setAdding(false);
  }

  return (
    <section className={`notes ${current ? "reading" : ""}`} aria-label={t("Catatan")}>
      <nav className="notes-side" aria-label={t("Kelompok catatan")}>
        <button className={`nav-item ${view.kind === "all" ? "active" : ""}`} aria-current={view.kind === "all" || undefined} onClick={() => nav({ kind: "all" })}>
          <IconNotes size={17} /> <span>{t("Semua catatan")}</span>{list && <span className="count">{list.length}</span>}
        </button>
        <button className={`nav-item ${view.kind === "pinned" ? "active" : ""}`} aria-current={view.kind === "pinned" || undefined} onClick={() => nav({ kind: "pinned" })}>
          <IconPin size={17} /> <span>{t("Disematkan")}</span>{list && <span className="count">{list.filter((n) => n.pinned).length}</span>}
        </button>
        <div className="section section-row">
          <span>{t("Label")}</span>
          <button className="icon-btn" aria-label={t("Label baru")} title={t("Label baru")} onClick={() => setAdding(true)}><IconPlus size={15} /></button>
        </div>
        {adding && <LabelForm value="" onCancel={() => setAdding(false)} onSave={async (name) => { nav({ kind: "label", name: store.addLabel(name) }); }} />}
        {labels.map((l) => (
          <LabelRow key={l.name} name={l.name} count={l.count} active={view.kind === "label" && view.name === l.name} onOpen={() => nav({ kind: "label", name: l.name })}
            onRename={async (name) => {
              const to = store.checkLabel(name, l.name);
              if (to !== l.name) await store.renameLabel(l.name, to);
              setView((v) => (v.kind === "label" && v.name === l.name ? { kind: "label", name: to } : v));
            }}
            onDelete={async () => {
              await store.renameLabel(l.name, "");
              setView((v) => (v.kind === "label" && v.name === l.name ? { kind: "all" } : v));
            }} />
        ))}
        {labels.length === 0 && !adding && <p className="note notes-side-note">{t("Belum ada label.")}</p>}
        {accountNote && <p className="note notes-account">{accountNote}</p>}
      </nav>

      <div className="notes-list">
        <div className="bar">
          <label className="search">
            <IconSearch size={16} />
            <input placeholder={t("Cari catatan…")} value={query} aria-label={t("Cari catatan")} onChange={(e) => setQuery(e.target.value)} />
            {query && <button aria-label={t("Hapus pencarian")} onClick={() => setQuery("")}><IconX size={14} /></button>}
          </label>
          <button className="btn-line" onClick={startNew} title={t("Catatan baru")}><IconPlus size={15} /> {t("Catatan baru")}</button>
        </div>
        {store.listError && (
          <div className="notes-alert" role="alert"><span className="error">{store.listError}</span><button className="link" onClick={() => void store.reload()}>{t("Coba lagi")}</button></div>
        )}
        <div key={turn} className={`notes-scroll ${turn ? "enter" : ""}`} role="group" aria-label={t("Daftar catatan")}>
          {unsaved.map((s) => {
            const text = htmlToText(s.html);
            const title = text.split("\n")[0];
            return (
              <button key={s.key} className={`note-card ${s === current ? "selected" : ""}`} aria-current={s === current || undefined} onClick={() => setActive(s)}>
                <span className="note-card-top"><b>{title || t("(tanpa judul)")}</b></span>
                <span className="note-card-preview">{previewLine(text, title)}</span>
                <span className="note-card-foot note-card-failed">{t("Belum tersimpan")}</span>
              </button>
            );
          })}
          {!list && !store.listError && <p className="note notes-empty notes-wait">{t("Memuat…")}</p>}
          {list && rows.length === 0 && unsaved.length === 0 && (
            <div className="note notes-empty">{query ? <IconSearch size={30} stroke={1.3} aria-hidden /> : <IconNotes size={30} stroke={1.3} aria-hidden />}<p>{query ? t("Tidak ada yang cocok.") : t("Belum ada catatan.")}</p></div>
          )}
          {rows.map((n) => {
            const on = current?.uid === n.uid;
            const files = n.files.some((f) => !f.cid);
            return (
              <button key={n.uid} className={`note-card ${on ? "selected" : ""}`} aria-current={on || undefined} onClick={() => setActive(store.open(n.uid))}>
                <span className="note-card-top">
                  <b>{n.title || t("(tanpa judul)")}</b>
                  {n.readOnly && <IconLock size={13} aria-hidden />}
                  {files && <IconPaperclip size={13} role="img" aria-label={t("Ada lampiran")} />}
                  {n.pinned && <IconPinFilled size={13} role="img" aria-label={t("Disematkan")} />}
                </span>
                <span className="note-card-preview">{previewLine(n.text, n.title)}</span>
                <span className="note-card-foot">
                  <time dateTime={n.updated}>{shortTime(n.updated)}</time>
                  {failed.has(n.uid) ? <span className="note-card-failed">{t("Belum tersimpan")}</span> : n.labels.length > 0 && <span className="note-card-labels">{n.labels.map((l) => <Fragment key={l}><span className="note-chip">{l}</span>{" "}</Fragment>)}</span>}
                </span>
              </button>
            );
          })}
        </div>
      </div>

      <div className="notes-detail">
        {current ? <NotePane key={current.key} store={store} session={current} labels={labels.map((l) => l.name)} onClose={() => setActive(null)} />
          : empty ?? <div className="placeholder"><div><IconNotes size={44} stroke={1.2} /><p>{t("Pilih catatan untuk dibuka")}</p></div></div>}
      </div>
    </section>
  );
}

function LabelForm({ value, onSave, onCancel }: { value: string; onSave: (name: string) => Promise<void>; onCancel: () => void }) {
  const [name, setName] = useState(value);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  async function save() {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await onSave(name);
      onCancel();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  }
  return (
    <div className="folder-edit">
      <input autoFocus aria-label={value ? t("Nama label") : t("Nama label baru")} value={name} disabled={busy}
        onChange={(e) => { setName(e.target.value); setError(""); }}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); void save(); }
          if (e.key === "Escape") { e.stopPropagation(); onCancel(); }
        }} />
      <div className="folder-edit-actions">
        <button className="link" disabled={busy} onClick={() => void save()}>{t("Simpan")}</button>
        <button className="link" disabled={busy} onClick={onCancel}>{t("Batal")}</button>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  );
}

function LabelRow({ name, count, active, onOpen, onRename, onDelete }: {
  name: string; count: number; active: boolean; onOpen: () => void; onRename: (name: string) => Promise<void>; onDelete: () => Promise<void>;
}) {
  const [mode, setMode] = useState<"idle" | "menu" | "rename" | "confirm">("idle");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  if (mode === "rename") return <LabelForm value={name} onSave={onRename} onCancel={() => setMode("idle")} />;

  async function remove() {
    setBusy(true);
    setError("");
    try {
      await onDelete();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  }

  return (
    <div className="folder-row" onKeyDown={(e) => { if (e.key === "Escape") setMode("idle"); }}>
      <button className={`nav-item ${active ? "active" : ""}`} aria-current={active || undefined} title={name} onClick={onOpen}>
        <IconTag size={17} /> <span>{name}</span><span className="count">{count}</span>
      </button>
      <button className="folder-more icon-btn" aria-label={t("Menu {name}", { name })} aria-expanded={mode !== "idle"} onClick={() => { setError(""); setMode(mode === "idle" ? "menu" : "idle"); }}>
        <IconDots size={15} />
      </button>
      {mode === "menu" && (
        <div className="folder-menu">
          <button className="link" onClick={() => setMode("rename")}>{t("Ubah nama")}</button>
          <button className="link" onClick={() => setMode("confirm")}>{t("Hapus")}</button>
        </div>
      )}
      {mode === "confirm" && (
        <div className="folder-menu">
          <span className="note">{t("Hapus label? Catatannya tetap ada.")}</span>
          <button className="link danger" disabled={busy} onClick={() => void remove()}>{t("Ya, hapus")}</button>
          <button className="link" disabled={busy} onClick={() => setMode("idle")}>{t("Batal")}</button>
          {error && <p className="error" role="alert">{error}</p>}
        </div>
      )}
    </div>
  );
}

function NoteLabels({ all, selected, onToggle, onCreate, onClose }: {
  all: string[]; selected: string[]; onToggle: (name: string) => void; onCreate: (name: string) => Promise<void>; onClose: () => void;
}) {
  const [creating, setCreating] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    box.current?.focus();
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    const down = (e: MouseEvent) => { if (!(e.target as Element).closest?.(".label-menu, [data-label-button]")) onClose(); };
    window.addEventListener("keydown", key);
    window.addEventListener("mousedown", down);
    return () => { window.removeEventListener("keydown", key); window.removeEventListener("mousedown", down); };
  }, [onClose]);
  return (
    <div ref={box} tabIndex={-1} className="label-menu notes-label-menu" role="dialog" aria-label={t("Label catatan")}>
      {all.map((l) => (
        <label key={l} className="label-item"><input type="checkbox" checked={selected.includes(l)} onChange={() => onToggle(l)} /><span>{l}</span></label>
      ))}
      {all.length === 0 && !creating && <p className="note">{t("Belum ada label.")}</p>}
      {creating ? <LabelForm value="" onSave={onCreate} onCancel={() => setCreating(false)} />
        : <button className="link" onClick={() => setCreating(true)}>{t("Label baru…")}</button>}
      <button className="link" onClick={onClose}>{t("Tutup")}</button>
    </div>
  );
}

function NotePane({ store, session: s, labels, onClose }: { store: NoteStore; session: Session; labels: string[]; onClose: () => void }) {
  const [labelsOpen, setLabelsOpen] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  /** Ikon sematan memantul hanya setelah ditekan, tidak saat catatan dibuka. */
  const [pinTapped, setPinTapped] = useState(false);
  const pane = useRef<HTMLDivElement>(null);
  const closeLabels = useMemo(() => () => setLabelsOpen(false), []);

  useLayoutEffect(() => {
    store.enter(s);
    s.focused = () => !!pane.current?.contains(document.activeElement);
    return () => { s.focused = undefined; store.leave(s); };
  }, [store, s]);

  async function remove() {
    setBusy(true);
    setError("");
    try {
      await store.remove(s);
      onClose();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  }

  const back = <button className="icon-btn notes-back" aria-label={t("Kembali ke daftar catatan")} title={t("Kembali ke daftar catatan")} onClick={onClose}><IconArrowLeft size={17} /></button>;
  if (s.loading || s.loadError) {
    return (
      <div className="notes-pane" ref={pane}>
        <div className="bar">{back}</div>
        {s.loadError ? <div className="notes-alert" role="alert"><span className="error">{s.loadError}</span><button className="link" onClick={() => store.retryLoad(s)}>{t("Coba lagi")}</button></div>
          : <p className="note notes-empty notes-wait" role="status">{t("Memuat…")}</p>}
      </div>
    );
  }

  const status = s.error ? t("Belum tersimpan") : s.running || dirty(s) ? t("Menyimpan…") : s.server ? t("Tersimpan") : "";
  return (
    <div className="notes-pane" ref={pane} onBlur={(e) => {
      // Versi baru dari perangkat lain ditunda sampai kursor keluar dari catatan.
      if (!s.remoteChanged || dirty(s) || s.running || (e.relatedTarget && pane.current?.contains(e.relatedTarget as Node)) || !document.hasFocus()) return;
      setTimeout(() => { if (s.remoteChanged && s.open) void store.fetch(s); }, 0);
    }}>
      <div className="bar">
        {back}
        <span className="notes-status">
          {s.server && <time dateTime={s.server.updated}>{t("Diubah {waktu}", { waktu: shortTime(s.server.updated) })}</time>}
          {!s.readOnly && <span role="status">{status && <span key={status} className={`notes-state ${s.error ? "failed" : s.running || dirty(s) ? "busy" : ""}`}>{status}</span>}</span>}
        </span>
        {!s.readOnly && <>
          <button className={`icon-btn ${s.pinned ? "on" : ""} ${pinTapped ? "pop" : ""}`} aria-pressed={s.pinned} aria-label={s.pinned ? t("Lepas sematan") : t("Sematkan")} title={s.pinned ? t("Lepas sematan") : t("Sematkan")}
            onClick={() => { setPinTapped(true); s.pinned = !s.pinned; store.change(s, true); }}>{s.pinned ? <IconPinFilled size={16} /> : <IconPin size={16} />}</button>
          <button className={`icon-btn ${labelsOpen ? "on" : ""}`} data-label-button aria-expanded={labelsOpen} aria-label={t("Label catatan")} title={t("Label catatan")} onClick={() => setLabelsOpen(!labelsOpen)}><IconTag size={16} /></button>
          <button className="icon-btn" aria-label={t("Hapus catatan")} title={t("Hapus catatan")} onClick={() => setConfirm(true)}><IconTrash size={16} /></button>
        </>}
      </div>
      {labelsOpen && (
        <NoteLabels all={labels} selected={s.labels} onClose={closeLabels}
          onToggle={(l) => { s.labels = s.labels.includes(l) ? s.labels.filter((x) => x !== l) : [...s.labels, l]; store.change(s, true); }}
          onCreate={async (name) => { const l = store.addLabel(name); s.labels = [...s.labels, l]; store.change(s, true); }} />
      )}
      {confirm && (
        <div className="notes-alert" role="alertdialog" aria-label={t("Hapus catatan")}>
          <span>{t("Hapus catatan ini?")}</span>
          <button className="btn-line danger" autoFocus disabled={busy} onClick={() => void remove()}>{t("Ya, hapus")}</button>
          <button className="btn-line" disabled={busy} onClick={() => { setConfirm(false); setError(""); }}>{t("Batal")}</button>
          {error && <span className="error" role="alert">{error}</span>}
        </div>
      )}
      {s.error && (
        <div className="notes-alert" role="alert">
          <span className="error">{t("Catatan belum tersimpan: {msg}", { msg: s.error })}</span>
          <button className="link" disabled={!!s.running} onClick={() => void store.flush(s)}>{t("Coba lagi")}</button>
        </div>
      )}
      {s.notice && (
        <div className="notes-alert" role="alert">
          <span className="error">{s.notice}</span>
          <button className="icon-btn" aria-label={t("Tutup")} onClick={() => { s.notice = ""; store.notify(); }}><IconX size={14} /></button>
        </div>
      )}
      {s.remoteChanged && !s.running && (
        <div className="notes-alert" role={dirty(s) ? "alert" : "status"}>
          <span>{dirty(s) ? t("Catatan ini sudah diubah di perangkat lain. Ketikan Anda belum disimpan.") : t("Catatan ini berubah di perangkat lain.")}</span>
          <button className="link" onClick={() => void store.fetch(s, true)}>{dirty(s) ? t("Muat versi terbaru (buang ketikan saya)") : t("Muat versi terbaru")}</button>
          {dirty(s) && <button className="link" onClick={() => void store.keepMine(s)}>{t("Simpan versi saya")}</button>}
        </div>
      )}
      {s.readOnly && (
        <p className="notes-alert notes-readonly"><IconLock size={15} aria-hidden /> <span>{t("Catatan ini hanya bisa dibaca. Formatnya dari aplikasi lain dan tidak bisa diubah di Lettra.")}</span></p>
      )}
      <NoteBody store={store} session={s} />
      <NoteFiles store={store} session={s} />
    </div>
  );
}

const FORMATS = ["bold", "italic", "underline", "strikeThrough", "insertUnorderedList", "insertOrderedList"] as const;
type Marks = Partial<Record<(typeof FORMATS)[number] | "heading" | "checklist", boolean>>;

function NoteBody({ store, session: s }: { store: NoteStore; session: Session }) {
  const box = useRef<HTMLDivElement>(null);
  const range = useRef<Range | null>(null);
  const photo = useRef<HTMLInputElement>(null);
  const attachment = useRef<HTMLInputElement>(null);
  const anchor = useRef<HTMLAnchorElement | null>(null);
  const [link, setLink] = useState<string | null>(null);
  const [linkError, setLinkError] = useState("");
  const [at, setAt] = useState<{ text: string; href: string } | null>(null);
  const [sure, setSure] = useState(false);
  const [openError, setOpenError] = useState("");
  const [marks, setMarks] = useState<Marks>({});
  const [said, setSaid] = useState("");

  const changed = () => {
    const el = box.current;
    if (!el) return;
    ensureLine(el);
    decorateChecklists(el);
    store.change(s);
  };

  function restore() {
    const el = box.current!;
    el.focus();
    const sel = window.getSelection();
    if (range.current && el.contains(range.current.startContainer)) {
      sel?.removeAllRanges();
      sel?.addRange(range.current);
    } else if (!sel?.rangeCount || !el.contains(sel.anchorNode)) {
      const end = document.createRange();
      end.selectNodeContents(el.lastElementChild ?? el);
      end.collapse(false);
      sel?.removeAllRanges();
      sel?.addRange(end);
    }
  }

  // Isi diambil saat editor dilepas, sebelum catatan lain menggantikannya.
  useLayoutEffect(() => {
    const el = box.current!;
    s.read = () => editorToHtml(el);
    s.insert = (html) => {
      restore();
      if (!html) return;
      insertCleanHtml(el, htmlToInsert(html, s.inline));
      changed();
    };
    return () => {
      if (!s.readOnly && dirty(s)) s.html = editorToHtml(el);
      s.read = undefined;
      s.insert = undefined;
    };
  }, [s]);

  useLayoutEffect(() => {
    const el = box.current!;
    const focused = el.contains(document.activeElement);
    el.innerHTML = htmlToEditor(s.html, s.inline);
    ensureLine(el);
    decorateChecklists(el);
    range.current = null;
    anchor.current = null;
    setAt(null);
    if (!s.uid || focused) restore();
  }, [s, s.epoch]);

  function showLink(a: HTMLAnchorElement | null) {
    if (a === anchor.current) return;
    anchor.current = a;
    setSure(false);
    setOpenError("");
    setAt(a ? { text: a.textContent ?? "", href: a.getAttribute("href") ?? "" } : null);
  }

  useEffect(() => {
    function onSelection() {
      const el = box.current;
      const sel = window.getSelection();
      if (!el || !sel?.rangeCount || !el.contains(sel.anchorNode) || s.readOnly) return;
      range.current = sel.getRangeAt(0).cloneRange();
      const node = sel.anchorNode instanceof Element ? sel.anchorNode : sel.anchorNode?.parentElement;
      showLink(node?.closest("a") ?? null);
      const next: Marks = { heading: !!node?.closest("h1, h2, h3, h4, h5, h6"), checklist: !!checklistItem(el, node ?? null) };
      for (const f of FORMATS) {
        try { next[f] = document.queryCommandState?.(f) ?? false; } catch { next[f] = false; }
      }
      if (next.checklist) next.insertUnorderedList = false;
      setMarks((old) => (JSON.stringify(old) === JSON.stringify(next) ? old : next));
    }
    document.addEventListener("selectionchange", onSelection);
    return () => document.removeEventListener("selectionchange", onSelection);
  }, [s]);

  function format(cmd: string, value?: string) {
    restore();
    document.execCommand?.(cmd, false, value);
    changed();
  }

  function list(cmd: "insertUnorderedList" | "insertOrderedList") {
    restore();
    const ul = checklistItem(box.current!, window.getSelection()?.anchorNode ?? null)?.parentElement;
    if (ul) {
      checklistToBullets(ul);
      if (cmd === "insertUnorderedList") { changed(); return; }
    }
    document.execCommand?.(cmd);
    changed();
  }

  function checklist() {
    restore();
    const sel = window.getSelection();
    if (!sel?.rangeCount) return;
    toggleChecklist(box.current!, sel.getRangeAt(0).cloneRange());
    changed();
  }

  function tick(li: HTMLElement) {
    setSaid(toggleItem(li) ? t("Butir dicentang") : t("Centang butir dilepas"));
    changed();
  }

  /** Butir yang kotak centangnya kena klik. Kotaknya digambar CSS di 26px pertama butir. */
  function tickedBox(e: React.MouseEvent): HTMLElement | null {
    if (s.readOnly || e.button !== 0 || (e.target as Element).closest("a, img")) return null;
    const li = checklistItem(box.current!, e.target as Node);
    if (!li) return null;
    const x = e.clientX - li.getBoundingClientRect().left;
    return x >= 0 && x < 26 ? li : null;
  }

  function applyLink() {
    let url = link?.trim() ?? "";
    if (url && !/^[a-z][a-z0-9+.-]*:/i.test(url)) url = /^[^\s/@]+@[^\s/@]+$/.test(url) ? `mailto:${url}` : `https://${url}`;
    if (!/^(https?:\/\/|mailto:)\S+$/i.test(url)) { setLinkError(t("Alamat tautan tidak valid. Pakai http, https, atau mailto.")); return; }
    setLink(null);
    restore();
    if (range.current && !range.current.collapsed && document.execCommand?.("createLink", false, url)) { changed(); return; }
    const href = escapeHtml(url).replace(/"/g, "&quot;");
    const text = window.getSelection()?.toString() || url;
    insertCleanHtml(box.current!, `<a href="${href}">${escapeHtml(text)}</a>`);
    changed();
  }

  function removeLink() {
    const a = anchor.current;
    if (!a?.isConnected) return;
    a.replaceWith(...a.childNodes);
    showLink(null);
    changed();
  }

  function visit() {
    if (!at) return;
    setSure(false);
    openLink(at.href).catch((e) => setOpenError(errorText(e)));
  }

  function addFiles(files: File[], inline: boolean) {
    if (files.length) void store.addFiles(s, files, inline);
  }

  const hold = (e: React.MouseEvent) => e.preventDefault();
  const tool = (label: string, icon: React.ReactNode, run: () => void, on?: boolean) => (
    <button type="button" className={`icon-btn ${on ? "on" : ""}`} aria-label={label} title={label} aria-pressed={on} onMouseDown={hold} onClick={run}>{icon}</button>
  );
  const verdict = at ? assessLink(at.text, at.href) : null;

  return <>
    {!s.readOnly && (
      <div className="notes-tools" role="toolbar" aria-label={t("Format catatan")}>
        {tool(t("Tebal"), <IconBold size={16} />, () => format("bold"), !!marks.bold)}
        {tool(t("Miring"), <IconItalic size={16} />, () => format("italic"), !!marks.italic)}
        {tool(t("Garis bawah"), <IconUnderline size={16} />, () => format("underline"), !!marks.underline)}
        {tool(t("Coret"), <IconStrikethrough size={16} />, () => format("strikeThrough"), !!marks.strikeThrough)}
        {tool(t("Judul bagian"), <IconHeading size={16} />, () => format("formatBlock", marks.heading ? "DIV" : "H2"), !!marks.heading)}
        <span className="sig-rich-sep" />
        {tool(t("Daftar"), <IconList size={16} />, () => list("insertUnorderedList"), !!marks.insertUnorderedList)}
        {tool(t("Daftar bernomor"), <IconListNumbers size={16} />, () => list("insertOrderedList"), !!marks.insertOrderedList)}
        <button type="button" className={`icon-btn ${marks.checklist ? "on" : ""}`} aria-label={t("Daftar centang")} title={t("Daftar centang. Centang butir dengan Ctrl atau ⌘ + Enter")}
          aria-pressed={!!marks.checklist} onMouseDown={hold} onClick={checklist}><IconListCheck size={16} /></button>
        <span className="sig-rich-sep" />
        {tool(t("Tautan"), <IconLink size={16} />, () => { setLinkError(""); setLink(link === null ? "" : null); })}
        {tool(t("Sisipkan gambar"), <IconPhoto size={16} />, () => photo.current?.click())}
        {tool(t("Lampirkan berkas"), <IconPaperclip size={16} />, () => attachment.current?.click())}
        <input ref={photo} type="file" accept="image/png,image/jpeg,image/gif,image/webp" multiple hidden data-testid="note-image"
          onChange={(e) => { addFiles(Array.from(e.target.files ?? []), true); e.target.value = ""; }} />
        <input ref={attachment} type="file" multiple hidden data-testid="note-attachment"
          onChange={(e) => { addFiles(Array.from(e.target.files ?? []), false); e.target.value = ""; }} />
      </div>
    )}
    {link !== null && (
      <form className="linkbar notes-linkbar" onSubmit={(e) => { e.preventDefault(); applyLink(); }}>
        <input autoFocus placeholder="https://" value={link} aria-label={t("Alamat tautan")} onChange={(e) => { setLink(e.target.value); setLinkError(""); }}
          onKeyDown={(e) => { if (e.key === "Escape") { setLink(null); restore(); } }} />
        <button type="submit" className="tool primary">{t("Sisipkan")}</button>
        {linkError && <span className="error" role="alert">{linkError}</span>}
      </form>
    )}
    {at && verdict && (
      <div className="notes-link" role="group" aria-label={t("Tautan")}>
        <span className="notes-link-url" title={at.href}>{at.href}</span>
        {sure ? <>
          <span className="warn-reasons">{verdict.reasons.join(". ")}</span>
          <span>{t("Tautan ini mencurigakan. Tetap buka?")}</span>
          <button className="link" onMouseDown={hold} onClick={visit}>{t("Ya, buka")}</button>
          <button className="link" onMouseDown={hold} onClick={() => setSure(false)}>{t("Batal")}</button>
        </> : <>
          <button className="icon-btn" aria-label={t("Buka tautan")} title={t("Buka tautan")} onMouseDown={hold} onClick={() => (verdict.level === "warn" ? setSure(true) : visit())}><IconExternalLink size={15} /></button>
          {!s.readOnly && <button className="icon-btn" aria-label={t("Lepas tautan")} title={t("Lepas tautan")} onMouseDown={hold} onClick={removeLink}><IconUnlink size={15} /></button>}
        </>}
        {openError && <span className="error" role="alert">{openError}</span>}
      </div>
    )}
    <div ref={box} className="notes-editor" contentEditable={!s.readOnly} suppressContentEditableWarning role={s.readOnly ? "document" : "textbox"} aria-multiline={s.readOnly ? undefined : true}
      aria-label={t("Isi catatan")} tabIndex={0}
      onInput={changed}
      onMouseDown={(e) => { if (tickedBox(e)) e.preventDefault(); }}
      onAuxClick={(e) => { if ((e.target as Element).closest("a")) e.preventDefault(); }}
      onClick={(e) => {
        const a = (e.target as Element).closest("a");
        if (a) {
          // Tautan tidak boleh menavigasi jendela aplikasi; dibuka lewat bilah tautan.
          e.preventDefault();
          showLink(a);
          return;
        }
        if (s.readOnly) { showLink(null); return; }
        const li = tickedBox(e);
        if (li) tick(li);
      }}
      onKeyDown={(e) => {
        if (s.readOnly || e.key !== "Enter" || e.nativeEvent.isComposing) return;
        const sel = window.getSelection();
        if (!sel?.rangeCount) return;
        const li = checklistItem(box.current!, sel.anchorNode);
        if (!li) return;
        if (e.metaKey || e.ctrlKey) { e.preventDefault(); tick(li); return; }
        if (!e.shiftKey && checklistEnter(box.current!, sel.getRangeAt(0))) { e.preventDefault(); changed(); }
      }}
      onDragOver={(e) => { if (e.dataTransfer.types.includes("Files")) e.preventDefault(); }}
      onDrop={(e) => {
        // Hanya berkas yang diterima; HTML seret tidak melewati sanitasi.
        e.preventDefault();
        if (s.readOnly) return;
        const files = Array.from(e.dataTransfer.files);
        if (!files.length) return;
        const point = document.caretRangeFromPoint?.(e.clientX, e.clientY);
        if (point && box.current?.contains(point.startContainer)) range.current = point;
        addFiles(files, true);
      }}
      onPaste={(e) => {
        e.preventDefault();
        if (s.readOnly) return;
        const html = e.clipboardData.getData("text/html");
        const files = Array.from(e.clipboardData.files ?? []);
        // "Salin gambar" di browser membawa berkas dan <img> jarak jauh: berkasnya yang dipakai.
        if (files.length && (!html || isOnlyImage(html))) { addFiles(files, true); return; }
        if (html) { store.paste(s, html); return; }
        const text = e.clipboardData.getData("text/plain");
        if (!text) return;
        if (!document.execCommand?.("insertText", false, text)) insertCleanHtml(box.current!, escapeHtml(text).replace(/\r?\n/g, "<br>"));
        changed();
      }} />
    <span className="notes-said" role="status">{said}</span>
  </>;
}

const isOnlyImage = (html: string) => htmlToText(html) === "";

/** Isi sisipan dengan gambar terisi, tanpa pembungkus baris untuk teks sebaris. */
function htmlToInsert(html: string, images: Map<string, NoteFile>): string {
  const ready = htmlToEditor(html, images);
  const m = /^<div>([\s\S]*)<\/div>$/.exec(ready);
  return m && !/^\s*<div/i.test(html) && !m[1].includes("<div") ? m[1] : ready;
}

function NoteFiles({ store, session: s }: { store: NoteStore; session: Session }) {
  const [preview, setPreview] = useState<NoteFile | null>(null);
  if (!s.attachments.length) return null;
  return (
    <div className="notes-files" role="group" aria-label={t("Lampiran catatan")}>
      {s.attachments.map((f, i) => {
        const image = INLINE_TYPES.test(f.mime) && !!f.data;
        return (
          <div className="attachment" key={`${f.name}-${i}`}>
            <button className="attachment-main" aria-label={image ? t("Buka {name}", { name: f.name }) : t("Unduh {name}", { name: f.name })} title={f.name} disabled={f.data == null}
              onClick={() => (image ? setPreview(f) : download(f))}>
              {image ? <IconPhoto size={17} /> : <IconPaperclip size={17} />}<span>{f.name}<small>{formatBytes(f.size)}</small></span>
            </button>
            {image && <button className="icon-btn" aria-label={t("Unduh {name}", { name: f.name })} title={t("Unduh")} onClick={() => download(f)}><IconDownload size={15} /></button>}
            {!s.readOnly && <button className="icon-btn" aria-label={t("Hapus {name}", { name: f.name })} title={t("Hapus")}
              onClick={() => { s.attachments = s.attachments.filter((x) => x !== f); s.notice = ""; store.change(s, true); }}><IconX size={14} /></button>}
          </div>
        );
      })}
      {preview && (
        <ImagePreview preview={{ kind: "image", data: `data:${preview.mime};base64,${preview.data}` }} name={preview.name}
          onDownload={() => { download(preview); setPreview(null); }} onClose={() => setPreview(null)} />
      )}
    </div>
  );
}
