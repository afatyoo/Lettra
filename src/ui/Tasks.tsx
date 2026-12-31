import type { ReactNode } from "react";
import { useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import {
  IconArrowDown, IconArrowLeft, IconArrowUp, IconCalendarDue, IconCalendarEvent, IconSquareCheck, IconChevronRight,
  IconCircleCheck, IconDots, IconFlag, IconGripVertical, IconInbox, IconList, IconMail, IconPlus, IconRepeat, IconSubtask, IconTrash, IconX,
} from "@tabler/icons-react";
import type { Task, TaskInput, TaskRule, TasksApi } from "../data/pim";
import { locale, t } from "../i18n";
import { errorText } from "../locales/errors";
import {
  addDays, datePart, dayText, duePatch, groupTasks, indexTasks, isDone, isOverdue, joinDue, listNames, localDate, moveItem, repeatValue, rootUid,
  simpleRule, subtaskCounts, subtasksOf, tasksIn, timePart, viewCounts, type TaskView,
} from "./taskLists";
import "./tasks.css";

const SAVE_DELAY = 800;
/** Sama dengan MAX_TITLE di tasks.rs. */
const MAX_TITLE = 200;

/** Sama dengan CHANGED di pim_sync.rs. */
const CHANGED = "Tugas ini sudah diubah di tempat lain";
const messageOf = (e: unknown) => String(e instanceof Error ? e.message : e);

type Patch = Partial<Task>;
type Entry = {
  /** Ketikan yang belum dikirim. Tidak pernah dibuang walau gagal disimpan. */
  patch: Patch;
  sending: Patch | null;
  /** Teks asli kolom yang dirapikan server (spasi di ujung), supaya ketikan tidak melompat. */
  echo: { field: "title" | "notes"; shown: string; saved: string }[];
  timer: ReturnType<typeof setTimeout> | null;
  error: string;
  saved: boolean;
  /** Status centang yang diminta tapi belum dijawab server. */
  done: boolean | null;
  toggles: number;
  /** Antrean per tugas: jawaban lama tidak bisa menimpa teks baru. */
  chain: Promise<unknown>;
};

/** Data dan antrean simpan. Hidup selama backend-nya, jadi ketikan yang gagal disimpan tetap ada setelah pindah layar. */
class TaskStore {
  base: Task[] = [];
  loaded = false;
  error = "";
  loadError = "";
  private entries = new Map<string, Entry>();
  private listeners = new Set<() => void>();
  private epoch = 0;
  private loadSeq = 0;
  private touched = new Map<string, number>();
  private gate: Promise<unknown> = Promise.resolve();
  private active = 0;

  /** Daftar yang tugas terakhirnya baru saja dihapus atau dipindah di sini; namanya harus tetap ada. */
  emptied = new Set<string>();

  /** uid lama ke uid baru untuk tugas yang dihapus di tempat lain lalu disimpan ulang. */
  renamed = new Map<string, string>();

  constructor(public api: TasksApi) {}

  subscribe(fn: () => void) {
    this.listeners.add(fn);
    return () => { this.listeners.delete(fn); };
  }

  private emit() {
    for (const fn of this.listeners) fn();
  }

  private entry(uid: string): Entry {
    let e = this.entries.get(uid);
    if (!e) {
      e = { patch: {}, sending: null, echo: [], timer: null, error: "", saved: false, done: null, toggles: 0, chain: Promise.resolve() };
      this.entries.set(uid, e);
    }
    return e;
  }

  private put(task: Task) {
    this.touch(task.uid);
    this.base = this.base.some((x) => x.uid === task.uid) ? this.base.map((x) => (x.uid === task.uid ? task : x)) : [...this.base, task];
  }

  private touch(uid: string) {
    this.epoch += 1;
    this.touched.set(uid, this.epoch);
  }

  setError(e: unknown) {
    this.error = e ? errorText(e) : "";
    this.emit();
  }

  /** Tugas dari server ditambah ketikan yang belum tersimpan. */
  tasks(): Task[] {
    return this.base.map((x) => {
      const e = this.entries.get(x.uid);
      if (!e) return x;
      const out = { ...x };
      for (const c of e.echo) if (x[c.field] === c.saved) out[c.field] = c.shown;
      Object.assign(out, e.sending, e.patch);
      if (e.done !== null && e.done !== isDone(x)) {
        out.status = e.done ? "done" : "todo";
        out.completedAt = e.done ? new Date().toISOString() : null;
      }
      return out;
    });
  }

  state(uid: string): { busy: boolean; dirty: boolean; saved: boolean; error: string } {
    const e = this.entries.get(uid);
    return { busy: !!e?.sending, dirty: !!e && Object.keys(e.patch).length > 0, saved: !!e?.saved, error: e?.error ?? "" };
  }

  failed(): string[] {
    return [...this.entries].filter(([, e]) => e.error).map(([uid]) => uid);
  }

  async load() {
    const seq = ++this.loadSeq;
    const from = this.epoch;
    try {
      const fresh = await this.api.tasks();
      if (seq !== this.loadSeq) return;
      // Yang berubah sejak permintaan ini dikirim lebih baru daripada jawabannya.
      const newer = (uid: string) => (this.touched.get(uid) ?? 0) > from;
      const got = new Set(fresh.map((x) => x.uid));
      const keep = (x: Task) => {
        const e = this.entries.get(x.uid);
        return newer(x.uid) || (!got.has(x.uid) && !!e && (!!e.sending || Object.keys(e.patch).length > 0));
      };
      this.base = [...fresh.filter((x) => !newer(x.uid)), ...this.base.filter(keep)];
      this.loaded = true;
      this.loadError = "";
      this.emit();
    } catch (e) {
      if (seq !== this.loadSeq) return;
      this.loadError = errorText(e);
      this.emit();
    }
  }

  edit(uid: string, patch: Patch) {
    const e = this.entry(uid);
    e.patch = { ...e.patch, ...patch };
    e.saved = false;
    if (e.timer) clearTimeout(e.timer);
    e.timer = setTimeout(() => void this.flush(uid), SAVE_DELAY);
    this.emit();
  }

  private queue<T>(uid: string, job: (e: Entry) => Promise<T>): Promise<T> {
    const e = this.entry(uid);
    const next = e.chain.then(async () => {
      await this.gate;
      this.active += 1;
      try { return await job(e); } finally { this.active -= 1; this.emit(); }
    });
    e.chain = next.catch(() => {});
    return next;
  }

  /** Simpan sekarang. false kalau gagal; ketikannya tetap disimpan di sini. */
  flush(uid: string): Promise<boolean> {
    const e = this.entry(uid);
    if (e.timer) { clearTimeout(e.timer); e.timer = null; }
    return this.queue(uid, () => this.push(uid, e));
  }

  private noteEmptied(names: string[]) {
    for (const name of names) if (name && !this.base.some((x) => x.list === name)) this.emptied.add(name);
  }

  /** Kalau tugasnya berubah di tempat lain sejak dimuat, hanya kolom yang diubah di sini yang ditimpakan ke isi terbarunya. */
  private async save(base: Task, send: Patch): Promise<Task> {
    try {
      return await this.api.saveTask({ ...base, ...send });
    } catch (e) {
      if (messageOf(e) !== CHANGED) throw e;
      const fresh = (await this.api.tasks()).find((x) => x.uid === base.uid);
      if (!fresh) throw "Tugas tidak ditemukan";
      // Tanpa `updated` tidak diperiksa lagi, jadi ulangan ini tidak bisa ditolak dengan alasan yang sama.
      return this.api.saveTask({ ...fresh, ...send, updated: "" });
    }
  }

  private async push(uid: string, e: Entry): Promise<boolean> {
    const base = this.base.find((x) => x.uid === uid);
    if (!base) return true;
    const send = { ...e.patch };
    // Judul kosong tidak sah: tunggu sampai diisi, kolom lain tetap disimpan.
    const blank = send.title !== undefined && !send.title.trim();
    const wait: Patch = blank ? { title: send.title } : {};
    if (blank) delete send.title;
    if (Object.keys(send).length === 0) return true;
    e.patch = wait;
    e.sending = send;
    e.error = "";
    this.emit();
    try {
      const saved = await this.save(base, send);
      e.echo = (["title", "notes"] as const).flatMap((field) => {
        const shown = send[field];
        return shown !== undefined && shown !== saved[field] ? [{ field, shown, saved: saved[field] }] : [];
      });
      this.put(saved);
      if (send.list !== undefined) this.noteEmptied([base.list]);
      e.saved = true;
      return true;
    } catch (err) {
      if (messageOf(err) === "Tugas tidak ditemukan") return this.resave(uid, e, base, send);
      e.patch = { ...send, ...e.patch };
      e.error = errorText(err);
      return false;
    } finally {
      e.sending = null;
    }
  }

  /** Tugasnya sudah dihapus di tempat lain: isi yang sedang diubah disimpan lagi sebagai tugas baru. */
  private async resave(uid: string, e: Entry, base: Task, send: Patch): Promise<boolean> {
    // Induk yang juga dihapus disimpan ulang lebih dulu, supaya subtugas ikut induk barunya.
    if (base.parent && this.entries.has(base.parent)) await this.entries.get(base.parent)!.chain;
    const parent = base.parent ? this.renamed.get(base.parent) ?? base.parent : null;
    try {
      const saved = await this.api.saveTask({ ...base, ...send, uid: "", id: "", parent });
      this.renamed.set(uid, saved.uid);
      this.base = this.base.filter((x) => x.uid !== uid);
      this.touch(uid);
      this.put(saved);
      this.entries.delete(uid);
      // Ketikan yang datang selama menyimpan ulang pindah ke tugas baru.
      if (Object.keys(e.patch).length > 0) this.edit(saved.uid, e.patch);
      this.entry(saved.uid).saved = true;
      this.error = t("Tugas ini sudah dihapus di tempat lain, jadi disimpan lagi sebagai tugas baru.");
      return true;
    } catch (err) {
      e.patch = { ...send, ...e.patch };
      e.error = errorText(err);
      return false;
    }
  }

  /** Saat tugas ditinggalkan: judul yang dikosongkan kembali ke judul lama, sisanya langsung disimpan. */
  leave(uid: string) {
    const e = this.entries.get(uid);
    if (!e) return;
    if (e.patch.title !== undefined && !e.patch.title.trim()) {
      const { title: _title, ...rest } = e.patch;
      e.patch = rest;
      this.emit();
    }
    if (Object.keys(e.patch).length > 0) void this.flush(uid);
  }

  leaveAll() {
    for (const uid of [...this.entries.keys()]) this.leave(uid);
  }

  async flushAll(): Promise<boolean> {
    const dirty = [...this.entries].filter(([, e]) => e.sending || Object.keys(e.patch).length > 0).map(([uid]) => uid);
    return (await Promise.all(dirty.map((uid) => this.flush(uid)))).every(Boolean);
  }

  async add(input: TaskInput): Promise<boolean> {
    try {
      await this.gate;
      this.put(await this.api.saveTask({ uid: "", ...input }));
      this.error = "";
      this.emit();
      return true;
    } catch (e) {
      this.setError(e);
      return false;
    }
  }

  async toggle(uid: string, done: boolean) {
    const e = this.entry(uid);
    e.done = done;
    e.toggles += 1;
    this.emit();
    // Ketikan disimpan dulu, supaya tugas ulangan berikutnya memakai isi terbaru.
    const ok = await this.flush(uid);
    await this.queue(uid, async () => {
      const base = this.base.find((x) => x.uid === uid);
      try {
        // Centang yang sudah dibatalkan sebelum dikirim tidak perlu dikirim.
        if (!ok || !base || e.done !== done || isDone(base) === done) return;
        await this.api.toggleTask(uid, done);
        const now = this.base.find((x) => x.uid === uid) ?? base;
        this.put({ ...now, status: done ? "done" : "todo", percent: done ? 100 : 0, completedAt: done ? new Date().toISOString() : null });
        this.error = "";
      } catch (err) {
        this.error = errorText(err);
      } finally {
        e.toggles -= 1;
        if (e.toggles === 0) e.done = null;
      }
    });
    // Tugas berulang membuat tugas berikutnya di belakang layar.
    await this.load();
  }

  async remove(uid: string): Promise<boolean> {
    const family = [uid, ...subtasksOf(this.base, uid).map((x) => x.uid)];
    const stop = () => family.forEach((id) => { const e = this.entry(id); if (e.timer) clearTimeout(e.timer); e.timer = null; });
    stop();
    await Promise.all(family.slice(1).map((id) => this.entry(id).chain));
    return this.queue(uid, async () => {
      try {
        await this.api.deleteTask(uid);
        stop();
        family.forEach((id) => { this.touch(id); this.entries.delete(id); });
        const lists = this.base.filter((x) => family.includes(x.uid)).map((x) => x.list);
        this.base = this.base.filter((x) => !family.includes(x.uid));
        this.noteEmptied(lists);
        this.error = "";
        return true;
      } catch (err) {
        this.error = errorText(err);
        family.forEach((id) => { const p = this.entry(id).patch; if (Object.keys(p).length > 0) this.edit(id, {}); });
        return false;
      }
    });
  }

  /** Melempar error supaya form nama daftar bisa menampilkannya. */
  async renameList(from: string, to: string) {
    await this.flushAll();
    while (this.active > 0) await new Promise((r) => setTimeout(r, 20));
    // Simpanan lain menunggu, supaya tidak mengirim nama daftar yang lama.
    const work = this.base.some((x) => x.list === from) ? this.api.renameTaskList(from, to) : Promise.resolve();
    this.gate = work.catch(() => {});
    await work;
    this.base = this.base.map((x) => {
      if (x.list !== from) return x;
      this.touch(x.uid);
      return { ...x, list: to };
    });
    for (const e of this.entries.values()) if (e.patch.list === from) e.patch = { ...e.patch, list: to };
    this.emit();
  }
}

// Per akun, bukan per objek backend: App membuat backend baru setiap pindah akun.
const stores = new Map<string, TaskStore>();
const loose = new WeakMap<TasksApi, TaskStore>();

function storeFor(api: TasksApi): TaskStore {
  const account = (api as { account?: string }).account;
  let s = account ? stores.get(account) : loose.get(api);
  if (!s) {
    s = new TaskStore(api);
    if (account) stores.set(account, s); else loose.set(api, s);
  }
  s.api = api;
  return s;
}

/** Daftar baru yang masih kosong hanya ada di perangkat ini, dipisah per akun. */
function localListsKey(backend: TasksApi) {
  return `lettra.taskLists:${(backend as { account?: string }).account ?? ""}`;
}

function readLocalLists(key: string): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && x !== "") : [];
  } catch {
    return [];
  }
}

const PRIORITIES: { value: Task["priority"]; text: string }[] = [
  { value: "high", text: "Tinggi" },
  { value: "normal", text: "Normal" },
  { value: "low", text: "Rendah" },
];

const REPEATS: { value: string; text: string }[] = [
  { value: "none", text: "Tidak berulang" },
  { value: "daily", text: "Setiap hari" },
  { value: "weekly", text: "Setiap minggu" },
  { value: "monthly", text: "Setiap bulan" },
  { value: "yearly", text: "Setiap tahun" },
];

const REMINDERS: { value: string; text: string }[] = [
  { value: "", text: "Tidak ada" },
  { value: "0", text: "Pada waktunya" },
  { value: "10", text: "10 menit sebelumnya" },
  { value: "60", text: "1 jam sebelumnya" },
  { value: "1440", text: "1 hari sebelumnya" },
];

function dueText(due: string, now: Date): string {
  const day = datePart(due);
  const d = localDate(due);
  const name = day === dayText(now) ? t("Hari ini")
    : day === dayText(addDays(now, 1)) ? t("Besok")
    : day === dayText(addDays(now, -1)) ? t("Kemarin")
    : d.toLocaleDateString(locale(), { weekday: "short", day: "numeric", month: "short", ...(d.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }) });
  return timePart(due) ? `${name}, ${d.toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" })}` : name;
}

const titleOf = (x: Task) => x.title.trim() || t("(tanpa judul)");

/** Satu daftar buatan pengguna, dengan menu ubah nama dan hapus seperti baris folder. */
function ListRow({ name, count, active, onOpen, onRename, onDelete }: {
  name: string;
  count: number;
  active: boolean;
  onOpen: () => void;
  /** Mengembalikan pesan error, kosong kalau berhasil. */
  onRename: (to: string) => Promise<string>;
  onDelete: () => Promise<string>;
}) {
  const [mode, setMode] = useState<"idle" | "menu" | "rename" | "confirm">("idle");
  const [draft, setDraft] = useState(name);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (mode !== "menu" && mode !== "confirm") return;
    const tutup = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) setMode("idle"); };
    window.addEventListener("mousedown", tutup);
    return () => window.removeEventListener("mousedown", tutup);
  }, [mode]);

  async function run(work: () => Promise<string>) {
    if (busy) return;
    setBusy(true);
    const message = await work();
    setBusy(false);
    setError(message);
    if (!message) setMode("idle");
  }

  if (mode === "rename") {
    return (
      <NameForm value={draft} error={error} busy={busy} onChange={(v) => { setDraft(v); setError(""); }}
        onSave={() => void run(() => onRename(draft))} onCancel={() => { setMode("idle"); setError(""); }} />
    );
  }
  return (
    <div className="folder-row" ref={ref}
      onKeyDown={(e) => { if (e.key === "Escape" && mode !== "idle") { e.stopPropagation(); setMode("idle"); } }}>
      <button className={`nav-item ${active ? "active" : ""}`} aria-current={active ? "true" : undefined} title={name} onClick={onOpen}>
        <IconList size={17} /> <span>{name}</span>
        {count > 0 && <span className="count">{count}</span>}
      </button>
      <button className="folder-more icon-btn" aria-label={t("Menu {name}", { name })} aria-expanded={mode !== "idle"}
        onClick={() => { setError(""); setMode(mode === "idle" ? "menu" : "idle"); }}>
        <IconDots size={15} />
      </button>
      {mode === "menu" && (
        <div className="folder-menu">
          <button className="link" autoFocus onClick={() => { setDraft(name); setMode("rename"); }}>{t("Ubah nama")}</button>
          <button className="link" onClick={() => setMode("confirm")}>{t("Hapus")}</button>
        </div>
      )}
      {mode === "confirm" && (
        <div className="folder-menu">
          <span className="note">{t("Hapus daftar ini? Tugasnya tetap ada, tanpa daftar.")}</span>
          <button className="link danger" disabled={busy} onClick={() => void run(onDelete)}>{t("Ya, hapus")}</button>
          <button className="link" autoFocus onClick={() => setMode("idle")}>{t("Batal")}</button>
          {error && <p className="error" role="alert">{error}</p>}
        </div>
      )}
    </div>
  );
}

function NameForm({ value, error, busy, onChange, onSave, onCancel }: {
  value: string;
  error: string;
  busy: boolean;
  onChange: (v: string) => void;
  onSave: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="folder-edit">
      <input autoFocus aria-label={t("Nama daftar")} placeholder={t("Nama daftar")} value={value} onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) onSave();
          if (e.key === "Escape") { e.stopPropagation(); onCancel(); }
        }} />
      <div className="folder-edit-actions">
        <button className="link" disabled={busy} onClick={onSave}>{t("Simpan")}</button>
        <button className="link" onClick={onCancel}>{t("Batal")}</button>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  );
}

function Subtasks({ parent, subs, store }: { parent: Task; subs: Task[]; store: TaskStore }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [ask, setAsk] = useState<string | null>(null);
  const [drag, setDrag] = useState<string | null>(null);
  const [over, setOver] = useState<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const focus = useRef<{ uid: string; part: string } | null>(null);
  const uids = subs.map((x) => x.uid);

  // Fokus tetap di baris yang dipindah, supaya bisa ditekan berulang kali.
  useEffect(() => {
    const want = focus.current;
    if (!want) return;
    focus.current = null;
    const row = [...(box.current?.querySelectorAll<HTMLElement>("[data-uid]") ?? [])].find((x) => x.dataset.uid === want.uid);
    const hit = row?.querySelector<HTMLButtonElement>(`[data-part="${want.part}"]:not(:disabled)`);
    (hit ?? row?.querySelector<HTMLElement>("[data-part]:not(:disabled)"))?.focus();
  });

  function move(uid: string, to: number, part?: string) {
    if (to < 0 || to >= subs.length) return;
    if (part) focus.current = { uid, part };
    moveItem(uids, uid, to).forEach((id, order) => {
      if (subs.find((x) => x.uid === id)?.order === order) return;
      store.edit(id, { order });
      void store.flush(id);
    });
  }

  async function add() {
    const title = text.trim();
    if (!title || busy) return;
    const sent = text;
    setBusy(true);
    const ok = await store.add({ title, parent: parent.uid, list: parent.list, order: Math.max(-1, ...subs.map((x) => x.order)) + 1 });
    setBusy(false);
    if (ok) setText((v) => (v.startsWith(sent) ? v.slice(sent.length) : v));
  }

  const done = subs.filter(isDone).length;
  return (
    <div className="task-subs" ref={box} role="group" aria-label={t("Subtugas")}>
      <div className="task-sub-head"><span>{t("Subtugas")}</span>{subs.length > 0 && <span>{done}/{subs.length}</span>}</div>
      {subs.length > 0 && <div className="task-progress" aria-hidden="true"><span style={{ transform: `scaleX(${done / subs.length})` }} /></div>}
      {subs.map((x, i) => {
        const error = store.state(x.uid).error;
        const from = drag ? uids.indexOf(drag) : -1;
        return (
          <div key={x.uid} data-uid={x.uid}
            className={`task-sub ${isDone(x) ? "done" : ""} ${drag === x.uid ? "dragging" : ""} ${over === x.uid && from !== i ? (from < i ? "over-end" : "over") : ""}`}
            onDragOver={(e) => { if (drag) { e.preventDefault(); setOver(x.uid); } }}
            onDrop={(e) => { if (!drag) return; e.preventDefault(); move(drag, i); setDrag(null); setOver(null); }}>
            <span className="task-grip" draggable title={t("Seret untuk mengurutkan")} aria-hidden="true"
              onDragStart={(e) => { e.dataTransfer?.setData("text/plain", x.uid); if (e.dataTransfer) e.dataTransfer.effectAllowed = "move"; setDrag(x.uid); }}
              onDragEnd={() => { setDrag(null); setOver(null); }}><IconGripVertical size={14} /></span>
            <input type="checkbox" checked={isDone(x)} aria-label={t("Selesaikan {name}", { name: titleOf(x) })} onChange={(e) => void store.toggle(x.uid, e.target.checked)} />
            <input type="text" maxLength={MAX_TITLE} data-part="title" value={x.title} aria-label={t("Judul subtugas {n}", { n: i + 1 })} title={error || undefined} aria-invalid={!!error}
              onChange={(e) => store.edit(x.uid, { title: e.target.value })} onBlur={() => store.leave(x.uid)}
              onKeyDown={(e) => {
                if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) { e.preventDefault(); move(x.uid, i + (e.key === "ArrowUp" ? -1 : 1), "title"); }
              }} />
            {ask === x.uid ? (
              <>
                <button className="link danger" autoFocus onClick={() => { setAsk(null); void store.remove(x.uid); }}>{t("Ya, hapus")}</button>
                <button className="link" onClick={() => setAsk(null)}>{t("Batal")}</button>
              </>
            ) : (
              <>
                <button className="icon-btn" data-part="up" disabled={i === 0} aria-label={t("Naikkan {name}", { name: titleOf(x) })} onClick={() => move(x.uid, i - 1, "up")}><IconArrowUp size={14} /></button>
                <button className="icon-btn" data-part="down" disabled={i === subs.length - 1} aria-label={t("Turunkan {name}", { name: titleOf(x) })} onClick={() => move(x.uid, i + 1, "down")}><IconArrowDown size={14} /></button>
                <button className="icon-btn" aria-label={t("Hapus {name}", { name: titleOf(x) })} onClick={() => setAsk(x.uid)}><IconX size={14} /></button>
              </>
            )}
          </div>
        );
      })}
      <input type="text" maxLength={MAX_TITLE} value={text} placeholder={t("Tambah subtugas")} aria-label={t("Tambah subtugas")} onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); void add(); } }} />
    </div>
  );
}

function Detail({ task, subs, lists, store, now, ask, setAsk, focusTitle, onOpenEmail, onToggle, onClose, onDeleted }: {
  task: Task;
  subs: Task[];
  lists: string[];
  store: TaskStore;
  now: Date;
  ask: boolean;
  setAsk: (v: boolean) => void;
  focusTitle: boolean;
  onOpenEmail?: (messageId: string) => void;
  onToggle: (done: boolean) => void;
  onClose: () => void;
  onDeleted: () => void;
}) {
  const uid = task.uid;
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const edit = (patch: Patch) => store.edit(uid, patch);
  const own = store.state(uid);
  const states = [own, ...subs.map((x) => store.state(x.uid))];
  const failed = [uid, ...subs.map((x) => x.uid)].filter((id) => store.state(id).error);
  const blank = !task.title.trim();
  const repeat = repeatValue(task.rule, task.due);
  // Aturan khusus diingat selama tugas terbuka, supaya salah pilih bisa dikembalikan.
  const custom = useRef<TaskRule | null>(null);
  if (repeat === "custom") custom.current = task.rule;
  // Kolom tanggal dan jam bawaan sempat kosong saat diketik ulang; jam dan zonanya jangan ikut hilang.
  const last = useRef({ time: "", zone: task.timeZone });
  const setDue = (date: string, time: string) => {
    if (!date && task.due) last.current.time = timePart(task.due);
    if (task.timeZone) last.current.zone = task.timeZone;
    edit(duePatch(task, joinDue(date, time), last.current.zone || zone));
  };
  const setList = (list: string) => {
    for (const x of subs) if (x.list === task.list) store.edit(x.uid, { list });
    edit({ list });
  };
  const reminder = task.alertMinutes === null ? "" : String(task.alertMinutes);
  const id = (name: string) => `task-${name}`;
  const [busy, setBusy] = useState(false);
  const cancel = useRef<HTMLButtonElement>(null);
  useEffect(() => { if (ask) cancel.current?.focus(); }, [ask]);

  useEffect(() => () => store.leave(uid), [store, uid]);

  async function hapus() {
    setBusy(true);
    const ok = await store.remove(uid);
    setBusy(false);
    if (ok) onDeleted();
  }

  return (
    <div className="task-detail" role="region" aria-label={t("Rincian tugas")}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        if (ask) setAsk(false); else onClose();
      }}>
      <div className="bar">
        <button className="icon-btn task-back" aria-label={t("Kembali")} title={t("Kembali")} onClick={onClose}><IconArrowLeft size={17} /></button>
        <div className="task-state">
          {failed.length > 0 ? (
            <>
              <p className="error" role="alert" title={store.state(failed[0]).error}>{t("Belum tersimpan: {msg}", { msg: store.state(failed[0]).error })}</p>
              <button className="link" onClick={() => failed.forEach((x) => void store.flush(x))}>{t("Coba lagi")}</button>
            </>
          ) : (
            <span role="status">
              {blank || subs.some((x) => !x.title.trim()) ? t("Judul harus diisi") : states.some((s) => s.busy || s.dirty) ? t("Menyimpan…") : states.some((s) => s.saved) ? t("Tersimpan") : ""}
            </span>
          )}
        </div>
        {task.emailId && onOpenEmail && (
          <button className="btn-line" onClick={() => onOpenEmail(task.emailId!)}><IconMail size={15} /> {t("Buka email")}</button>
        )}
      </div>
      <div className="task-detail-scroll">
        <div className="task-form">
          <div className="task-head">
            <input type="checkbox" checked={isDone(task)} aria-label={t("Selesaikan {name}", { name: titleOf(task) })} onChange={(e) => onToggle(e.target.checked)} />
            <input type="text" maxLength={MAX_TITLE} autoFocus={focusTitle} value={task.title} aria-label={t("Judul")} aria-invalid={blank} placeholder={t("Judul")} onChange={(e) => edit({ title: e.target.value })} />
          </div>
          {task.title.length >= MAX_TITLE - 20 && <p className="note">{t("Judul paling banyak {max} karakter ({n}/{max}).", { max: MAX_TITLE, n: task.title.length })}</p>}
          {task.start && <p className="note">{t("Mulai: {when} (diatur di aplikasi lain).", { when: dueText(task.start, now) })}</p>}
          <div className="task-field">
            <label htmlFor={id("notes")}>{t("Catatan")}</label>
            <textarea id={id("notes")} rows={4} value={task.notes} onChange={(e) => edit({ notes: e.target.value })} />
          </div>
          <div className="task-grid">
            <div className="task-field">
              <label htmlFor={id("due")}>{t("Tenggat")}</label>
              <input id={id("due")} type="date" value={datePart(task.due)} onChange={(e) => setDue(e.target.value, task.due ? timePart(task.due) : last.current.time)} />
            </div>
            <div className="task-field">
              <label htmlFor={id("time")}>{t("Jam (opsional)")}</label>
              <input id={id("time")} type="time" value={timePart(task.due)} disabled={!task.due} onChange={(e) => setDue(datePart(task.due), e.target.value)} />
            </div>
            <div className="task-field">
              <label htmlFor={id("priority")}>{t("Prioritas")}</label>
              <select id={id("priority")} value={task.priority} onChange={(e) => edit({ priority: e.target.value as Task["priority"] })}>
                {PRIORITIES.map((o) => <option key={o.value} value={o.value}>{t(o.text)}</option>)}
              </select>
            </div>
            <div className="task-field">
              <label htmlFor={id("list")}>{t("Daftar")}</label>
              <select id={id("list")} value={task.list} onChange={(e) => setList(e.target.value)}>
                <option value="">{t("Tanpa daftar")}</option>
                {lists.map((name) => <option key={name} value={name}>{name}</option>)}
              </select>
            </div>
            <div className="task-field">
              <label htmlFor={id("repeat")}>{t("Ulangi")}</label>
              <select id={id("repeat")} value={repeat}
                onChange={(e) => {
                  const v = e.target.value;
                  const rule = v === "none" ? null : v === "custom" ? custom.current : simpleRule(v);
                  // Pengulangan dihitung dari tenggat, jadi tanpa tenggat dipakai hari ini.
                  edit({ rule, ...(rule && !task.due ? duePatch(task, dayText(now), zone) : {}) });
                }}>
                {REPEATS.map((o) => <option key={o.value} value={o.value}>{t(o.text)}</option>)}
                {custom.current && <option value="custom">{t("Khusus")}</option>}
              </select>
            </div>
            <div className="task-field">
              <label htmlFor={id("alert")}>{t("Pengingat")}</label>
              <select id={id("alert")} value={reminder} disabled={!task.due} onChange={(e) => edit({ alertMinutes: e.target.value === "" ? null : Number(e.target.value) })}>
                {REMINDERS.map((o) => <option key={o.value} value={o.value}>{t(o.text)}</option>)}
                {!REMINDERS.some((o) => o.value === reminder) && <option value={reminder}>{t("{n} menit sebelumnya", { n: reminder })}</option>}
              </select>
            </div>
          </div>
          {!task.due && <p className="note">{t("Isi tenggat dulu untuk memakai jam dan pengingat.")}</p>}
          {task.due && !timePart(task.due) && task.alertMinutes !== null && <p className="note">{t("Tanpa jam, pengingat dihitung dari pukul 09.00.")}</p>}
          {task.timeZone && task.timeZone !== zone && <p className="note">{t("Jam ini memakai zona waktu {zone}.", { zone: task.timeZone })}</p>}
          <Subtasks parent={task} subs={subs} store={store} />
          <div className="task-foot">
            {ask ? (
              <>
                <span className="note">{subs.length > 0 ? t("Hapus tugas ini beserta subtugasnya?") : t("Hapus tugas ini?")}</span>
                <button className="btn-line danger" disabled={busy} onClick={() => void hapus()}>{t("Ya, hapus")}</button>
                <button className="btn-line" ref={cancel} onClick={() => setAsk(false)}>{t("Batal")}</button>
              </>
            ) : (
              <button className="btn-line" onClick={() => setAsk(true)}><IconTrash size={14} /> {t("Hapus")}</button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

export function Tasks({ backend, accountNote, refresh, onOpenEmail, initialUid, request = 0, empty }: {
  /** Isi panel kanan selama belum ada tugas dipilih. */
  empty?: ReactNode;
  backend: TasksApi;
  accountNote?: string;
  refresh: number;
  onOpenEmail?: (messageId: string) => void;
  initialUid?: string | null;
  /** Naik tiap kali diminta membuka, supaya tugas yang sama bisa dibuka lagi setelah ditutup. */
  request?: number;
}) {
  const store = useMemo(() => storeFor(backend), [backend]);
  const [, redraw] = useReducer((n: number) => n + 1, 0);
  const [view, setView] = useState<TaskView>({ kind: initialUid ? "all" : "today" });
  const [openUid, setOpenUid] = useState<string | null>(initialUid ?? null);
  const [focusTitle, setFocusTitle] = useState(false);
  const [ask, setAsk] = useState(false);
  const [showDone, setShowDone] = useState(false);
  const [quick, setQuick] = useState("");
  const [busy, setBusy] = useState(false);
  const [newList, setNewList] = useState<string | null>(null);
  const [listError, setListError] = useState("");
  const listsKey = localListsKey(backend);
  const [localLists, setLocalLists] = useState<string[]>(() => readLocalLists(listsKey));
  const root = useRef<HTMLElement>(null);
  const quickRef = useRef<HTMLInputElement>(null);
  const wantFocus = useRef<string | null>(null);
  /** Posisi baris sebelum satu baris pergi, dibaca sekali setelah daftar digambar ulang. */
  const before = useRef<Map<HTMLElement, number> | null>(null);

  useEffect(() => store.subscribe(redraw), [store]);
  useEffect(() => { void store.load(); }, [store, refresh]);
  useEffect(() => {
    const keluar = () => store.leaveAll();
    window.addEventListener("pagehide", keluar);
    return () => { window.removeEventListener("pagehide", keluar); keluar(); };
  }, [store]);
  // Terlambat dan Hari ini ikut bergeser selama layar terbuka.
  useEffect(() => {
    const timer = setInterval(redraw, 60_000);
    return () => clearInterval(timer);
  }, []);
  useEffect(() => {
    if (!initialUid) return;
    setOpenUid(initialUid);
    setView({ kind: "all" });
    setAsk(false);
  }, [initialUid, request]);

  const now = new Date();
  const tasks = store.tasks();
  const byUid = indexTasks(tasks);
  const counts = viewCounts(tasks, now);
  const subCounts = subtaskCounts(tasks);
  const names = listNames(tasks, view.kind === "list" ? [...localLists, view.name] : localLists);
  const { open, done } = tasksIn(tasks, view, now);
  const onlyDone = view.kind === "done";
  const groups = onlyDone ? [] : groupTasks(open, now);
  const heads = groups.length > 1 || (view.kind !== "list" && view.kind !== "all" && groups[0]?.id !== "today");
  const shown = onlyDone ? done : [...groups.flatMap((g) => g.tasks), ...(showDone ? done : [])];
  // Subtugas yang diminta dari luar dibuka lewat induknya.
  const hit = openUid ? byUid.get(store.renamed.get(openUid) ?? openUid) : undefined;
  const current = hit ? byUid.get(rootUid(hit, byUid)) : undefined;
  const otherFailed = store.failed().filter((uid) => {
    const x = byUid.get(uid);
    return x && (!current || rootUid(x, byUid) !== current.uid);
  });

  function saveLocal(next: string[]) {
    setLocalLists(next);
    try { localStorage.setItem(listsKey, JSON.stringify(next)); } catch { /* penyimpanan tidak tersedia */ }
  }

  // Daftar yang sudah punya tugas tersimpan di tugasnya, jadi catatan lokalnya dilepas.
  const real = listNames(store.base).join("\n");
  useEffect(() => {
    const used = new Set(real.split("\n"));
    const next = [...new Set([...localLists, ...store.emptied])].filter((x) => !used.has(x));
    store.emptied.clear();
    if (next.join("\n") !== localLists.join("\n")) saveLocal(next);
  });

  useEffect(() => {
    const uid = wantFocus.current;
    if (!uid) return;
    wantFocus.current = null;
    rowButton(uid)?.focus();
  });

  // Baris di bawahnya menunggu sebentar di tempat lama, lalu naik mengisi celah.
  useLayoutEffect(() => {
    const old = before.current;
    if (!old) return;
    before.current = null;
    for (const [el, top] of old) {
      const gap = el.isConnected ? top - el.getBoundingClientRect().top : 0;
      if (gap) el.animate([{ transform: `translateY(${gap}px)` }, { transform: "none" }], { duration: 260, delay: 300, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)", fill: "backwards" });
    }
  });

  /** Bayangan baris yang dicentang tinggal sesaat lalu memudar. Hanya gambar: data dan fokus sudah pindah duluan. */
  function farewell(uid: string, value: boolean) {
    const line = rowButton(uid)?.closest<HTMLElement>(".task-row");
    const box = line?.closest<HTMLElement>(".list-scroll");
    if (!line || !box || typeof line.animate !== "function" || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    const at = line.getBoundingClientRect();
    const frame = box.getBoundingClientRect();
    before.current = new Map([...box.querySelectorAll<HTMLElement>('[role="listitem"], .date-head, .task-done-head')]
      .filter((el) => el !== line).map((el) => [el, el.getBoundingClientRect().top]));
    const ghost = line.cloneNode(true) as HTMLElement;
    ghost.className = `task-row task-ghost ${value ? "ticked" : ""}`;
    ghost.removeAttribute("role");
    ghost.setAttribute("aria-hidden", "true");
    ghost.inert = true;
    const check = ghost.querySelector("input");
    if (check) check.checked = value;
    Object.assign(ghost.style, { top: `${at.top - frame.top + box.scrollTop}px`, left: `${at.left - frame.left}px`, width: `${at.width}px` });
    box.append(ghost);
    const fade = ghost.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 160, delay: 260, easing: "ease-out", fill: "both" });
    fade.onfinish = fade.oncancel = () => ghost.remove();
  }

  function rowButtons(): HTMLButtonElement[] {
    return [...(root.current?.querySelectorAll<HTMLButtonElement>('[role="listitem"] .task-open') ?? [])];
  }
  function rowButton(uid: string) {
    return rowButtons().find((x) => x.dataset.uid === uid);
  }

  function go(next: TaskView) {
    setView(next);
    setOpenUid(null);
    setAsk(false);
    setShowDone(false);
  }

  function openTask(uid: string, keyboard = false) {
    setFocusTitle(keyboard);
    setOpenUid(uid);
    setAsk(false);
  }

  function close() {
    if (current) wantFocus.current = current.uid;
    setOpenUid(null);
    setAsk(false);
  }

  /** Baris yang dicentang pindah tempat, jadi fokus papan ketik diteruskan ke baris sebelahnya. */
  function tick(x: Task, value: boolean) {
    const i = shown.findIndex((y) => y.uid === x.uid);
    wantFocus.current = (shown[i + 1] ?? shown[i - 1])?.uid ?? null;
    farewell(x.uid, value);
    void store.toggle(x.uid, value);
  }

  async function quickAdd() {
    const title = quick.trim();
    if (!title || busy) return;
    const sent = quick;
    const input: TaskInput = { title };
    if (view.kind === "list") input.list = view.name;
    if (view.kind === "today") input.due = dayText(new Date());
    // Tanpa tenggat, tugas baru tidak akan terlihat di Mendatang.
    if (view.kind === "upcoming") input.due = dayText(addDays(new Date(), 1));
    setBusy(true);
    const ok = await store.add(input);
    setBusy(false);
    if (ok) setQuick((v) => (v.startsWith(sent) ? v.slice(sent.length) : v));
  }

  function nameProblem(name: string, old?: string): string {
    if (!name) return t("Nama daftar harus diisi");
    // CATEGORIES dipisah koma di berkas tugas.
    if (name.includes(",")) return t("Nama daftar tidak boleh memakai koma");
    if (names.some((x) => x !== old && x.toLowerCase() === name.toLowerCase())) return t("Nama daftar sudah dipakai");
    return "";
  }

  function addList() {
    const name = (newList ?? "").trim();
    const problem = nameProblem(name);
    if (problem) { setListError(problem); return; }
    saveLocal([...localLists, name]);
    setNewList(null);
    go({ kind: "list", name });
    quickRef.current?.focus();
  }

  async function changeList(from: string, to: string): Promise<string> {
    try {
      await store.renameList(from, to);
    } catch (e) {
      return errorText(e);
    }
    saveLocal(localLists.flatMap((x) => (x !== from ? [x] : to ? [to] : [])));
    setView((v) => (v.kind === "list" && v.name === from ? (to ? { kind: "list", name: to } : { kind: "all" }) : v));
    void store.load();
    return "";
  }

  async function renameList(from: string, raw: string): Promise<string> {
    const to = raw.trim();
    if (to === from) return "";
    return nameProblem(to, from) || changeList(from, to);
  }

  function onListKey(e: React.KeyboardEvent) {
    const buttons = rowButtons();
    const at = buttons.indexOf(e.target as HTMLButtonElement);
    if (at < 0 || e.metaKey || e.ctrlKey || e.altKey) return;
    const to = e.key === "ArrowDown" ? at + 1 : e.key === "ArrowUp" ? at - 1 : e.key === "Home" ? 0 : e.key === "End" ? buttons.length - 1 : null;
    if (to !== null) {
      e.preventDefault();
      if (to < 0) quickRef.current?.focus(); else buttons[Math.min(to, buttons.length - 1)].focus();
      return;
    }
    const task = shown[at];
    if (e.key === " " && task) { e.preventDefault(); if (!e.repeat) tick(task, !isDone(task)); }
    if (e.key === "Delete" && task) { e.preventDefault(); openTask(task.uid); setAsk(true); }
  }

  const smart = [
    { kind: "today" as const, text: t("Hari ini"), icon: IconCalendarDue, count: counts.today },
    { kind: "upcoming" as const, text: t("Mendatang"), icon: IconCalendarEvent, count: counts.upcoming },
    { kind: "all" as const, text: t("Semua"), icon: IconInbox, count: counts.all },
    // "Selesai" di kamus berarti akhir acara, jadi kuncinya dibedakan.
    { kind: "done" as const, text: t("Sudah selesai"), icon: IconCircleCheck, count: counts.done },
  ];
  const title = view.kind === "list" ? view.name : smart.find((s) => s.kind === view.kind)!.text;

  const EmptyIcon = view.kind === "list" ? IconList : smart.find((s) => s.kind === view.kind)!.icon;

  const row = (x: Task) => {
    const sub = subCounts.get(x.uid);
    const late = isOverdue(x, now);
    return (
      <div key={x.uid} className={`task-row ${isDone(x) ? "done" : ""} ${x.uid === current?.uid ? "selected" : ""} ${x.priority === "high" ? "urgent" : ""}`} role="listitem">
        <input type="checkbox" checked={isDone(x)} aria-label={t("Selesaikan {name}", { name: titleOf(x) })} onChange={(e) => tick(x, e.target.checked)} />
        <button className="task-open" data-uid={x.uid} aria-current={x.uid === current?.uid ? "true" : undefined} onClick={(e) => openTask(x.uid, e.detail === 0)}>
          <span className="task-title">{titleOf(x)}</span>
          {(x.due || x.rule || sub || x.emailId || (x.list && view.kind !== "list")) && (
            <span className="task-meta">
              {x.due && <span className={late ? "late" : ""} title={late ? t("Terlambat") : undefined}>{dueText(x.due, now)}</span>}
              {x.rule && <span role="img" aria-label={t("Berulang")} title={t("Berulang")}><IconRepeat size={13} /></span>}
              {sub && <span aria-label={t("{done} dari {total} subtugas selesai", sub)} title={t("{done} dari {total} subtugas selesai", sub)}><IconSubtask size={13} /> {sub.done}/{sub.total}</span>}
              {x.emailId && <span role="img" aria-label={t("Dari email")} title={t("Dari email")}><IconMail size={13} /></span>}
              {x.list && view.kind !== "list" && <span className="task-list-name">{x.list}</span>}
            </span>
          )}
        </button>
        {x.priority !== "normal" && (
          <span className={`task-flag ${x.priority}`} role="img" aria-label={x.priority === "high" ? t("Prioritas tinggi") : t("Prioritas rendah")}
            title={x.priority === "high" ? t("Prioritas tinggi") : t("Prioritas rendah")}><IconFlag size={14} fill={x.priority === "high" ? "currentColor" : "none"} /></span>
        )}
      </div>
    );
  };

  return (
    // Tombol pintas email (Delete, panah, huruf) di jendela tidak boleh ikut jalan dari sini.
    <section ref={root} className={`tasks ${current ? "open" : ""}`} aria-label={t("Tugas")}
      onKeyDown={(e) => { if (!e.metaKey && !e.ctrlKey) e.stopPropagation(); }}>
      <nav className="tasks-nav" aria-label={t("Daftar tugas")}>
        <div className="tasks-smart">
          {smart.map((s) => (
            <button key={s.kind} className={`nav-item ${view.kind === s.kind ? "active" : ""}`} aria-current={view.kind === s.kind ? "true" : undefined} title={s.text} onClick={() => go({ kind: s.kind })}>
              <s.icon size={17} /> <span>{s.text}</span>
              {s.count > 0 && <span className="count">{s.count}</span>}
            </button>
          ))}
        </div>
        <div className="section section-row">
          <span>{t("Daftar")}</span>
          <button className="icon-btn" aria-label={t("Daftar baru")} title={t("Daftar baru")} onClick={() => { setNewList(""); setListError(""); }}><IconPlus size={14} /></button>
        </div>
        {newList !== null && (
          <NameForm value={newList} error={listError} busy={false} onChange={(v) => { setNewList(v); setListError(""); }}
            onSave={addList} onCancel={() => { setNewList(null); setListError(""); }} />
        )}
        {names.map((name) => (
          <ListRow key={name} name={name} count={counts.lists.get(name) ?? 0} active={view.kind === "list" && view.name === name}
            onOpen={() => go({ kind: "list", name })} onRename={(to) => renameList(name, to)} onDelete={() => changeList(name, "")} />
        ))}
        {accountNote && <p className="note tasks-note">{accountNote}</p>}
      </nav>

      <div className="tasks-list">
        <div className="bar">
          {onlyDone ? <h2 className="cal-title">{title}</h2> : (
            <label className="search">
              <IconPlus size={16} />
              <input ref={quickRef} maxLength={MAX_TITLE} placeholder={t("Tambah tugas")} aria-label={t("Tambah tugas")} value={quick} onChange={(e) => setQuick(e.target.value)}
                onKeyDown={(e) => {
                  if (e.nativeEvent.isComposing) return;
                  if (e.key === "Enter") { e.preventDefault(); void quickAdd(); }
                  if (e.key === "ArrowDown") { e.preventDefault(); rowButtons()[0]?.focus(); }
                }} />
            </label>
          )}
        </div>
        {!onlyDone && (
          <div className="list-head"><div><h2>{title}</h2><small>{t("{n} tugas", { n: open.length })}</small></div></div>
        )}
        {store.loadError && (
          <p className="error task-error" role="alert"><span>{store.loadError}</span>
            <button className="link" onClick={() => void store.load()}>{t("Coba lagi")}</button>
          </p>
        )}
        {store.error && (
          <p className="error task-error" role="alert"><span>{store.error}</span>
            <button aria-label={t("Tutup pemberitahuan")} onClick={() => store.setError("")}><IconX size={12} /></button>
          </p>
        )}
        {otherFailed.length > 0 && (
          <p className="error task-error" role="alert"><span>{t("Perubahan di {n} tugas belum tersimpan.", { n: otherFailed.length })}</span>
            <button className="link" onClick={() => otherFailed.forEach((uid) => void store.flush(uid))}>{t("Coba lagi")}</button>
          </p>
        )}
        <div className="list-scroll" key={view.kind === "list" ? `list:${view.name}` : view.kind} onKeyDown={onListKey}>
          {!store.loaded && !store.loadError && <div className="empty">{t("Memuat…")}</div>}
          {store.loaded && (onlyDone ? done : open).length === 0 && (
            <div className="empty task-empty">
              <EmptyIcon size={36} stroke={1.3} aria-hidden="true" />
              <p>{onlyDone ? t("Belum ada tugas yang selesai.") : view.kind === "today" ? t("Tidak ada tugas untuk hari ini.") : t("Belum ada tugas di sini.")}</p>
            </div>
          )}
          {groups.map((g) => (
            <div key={g.id} role="list" aria-label={t(g.title)}>
              {heads && <div className="date-head" aria-hidden="true">{t(g.title)}</div>}
              {g.tasks.map(row)}
            </div>
          ))}
          {onlyDone && done.length > 0 && <div role="list" aria-label={title}>{done.map(row)}</div>}
          {!onlyDone && done.length > 0 && (
            <>
              <button className="task-done-head" aria-expanded={showDone} onClick={() => setShowDone(!showDone)}>
                <IconChevronRight size={14} /> {t("Sudah selesai")} ({done.length})
              </button>
              {showDone && <div className="task-done-list" role="list" aria-label={t("Sudah selesai")}>{done.map(row)}</div>}
            </>
          )}
        </div>
      </div>

      {current ? (
        <Detail key={current.uid} task={current} subs={subtasksOf(tasks, current.uid)} lists={names} store={store} now={now} ask={ask} setAsk={setAsk}
          focusTitle={focusTitle} onOpenEmail={onOpenEmail} onToggle={(v) => { farewell(current.uid, v); void store.toggle(current.uid, v); }} onClose={close} onDeleted={() => { setOpenUid(null); setAsk(false); }} />
      ) : (
        <div className="task-detail">{empty ?? <div className="placeholder"><div><IconSquareCheck size={44} stroke={1.2} /><p>{t("Pilih tugas untuk dilihat")}</p></div></div>}</div>
      )}
    </section>
  );
}
