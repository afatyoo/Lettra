import type { Backend, DraftPayload, Upload } from "../data/backend";
import type { Draft } from "./Composer";

// Draft lokal, satu entri per email yang sedang ditulis:
//   lettra.drafts.<akun>|<id>          baris pertama ringkasan (JSON), sisanya isi HTML
//   lettra.drafts.<akun>|<id>|files    lampiran, dipisah supaya tidak ditulis ulang tiap ketikan
//   lettra.drafts.<akun>|<id>|server   id draft di folder Draft server
// Yang tidak muat di localStorage ditahan di memori, jadi tidak hilang selama Lettra terbuka.
// Draft yang akan dienkripsi disimpan tersegel (awalan "sealed:"); isinya yang terbuka hanya ada di memori.

/** `ok`: aman walau Lettra ditutup. `noFiles`: lampirannya tidak muat. `memory`: isinya pun tidak muat. */
export type SaveResult = "ok" | "noFiles" | "memory";
type Meta = Omit<Draft, "id" | "account" | "html" | "files" | "saved" | "missingFiles"> & { savedAt: string; fileNames?: string[] };
export type DraftInfo = { id: string; account: string; to: string; subject: string; savedAt: string; /** Hanya ada di memori. */ unsaved: boolean; /** Tersegel dan kuncinya tidak bisa dibaca. */ locked?: boolean };

const PREFIX = "lettra.drafts.";
const base = (account: string, id: string) => `${PREFIX}${account}|${id}`;
const oldKey = (account: string) => `lettra.draft.${account}`;
const oldServerKey = (account: string) => `lettra.draft.server.${account}`;

const memory = new Map<string, string>();
const memoryFiles = new Map<string, Upload[]>();
const serverIds = new Map<string, string>();
/** Daftar lampiran yang terakhir ditulis, supaya tidak ditulis lagi bila tidak berubah. */
const writtenFiles = new Map<string, Upload[]>();

// ---------- draft email terenkripsi ----------

type Vault = { seal(text: string): Promise<string>; open(sealed: string): Promise<string> };
const SEALED = "sealed:";
let vault: Vault | null = null;
/** Isi draft tersegel yang sudah dibuka. */
const opened = new Map<string, string>();
const openedFiles = new Map<string, Upload[]>();
/** Isi yang terakhir disegel ke localStorage, per kunci. */
const sealedNow = new Map<string, string | Upload[]>();
/** Hasil penyegelan terakhir, kalau tidak sepenuhnya berhasil. */
const weak = new Map<string, SaveResult>();
const locked = new Set<string>();
const sealing = new Map<string, Promise<void>>();
const idOf = (key: string) => key.slice(key.lastIndexOf("|") + 1);

/** Dipasang aplikasi: draft email terenkripsi disegel dengan kunci dari penyimpanan kata sandi sistem. */
export function setVault(v: Vault | null): Promise<void> {
  vault = v;
  return openSealed();
}

/** Buka semua draft tersegel. Yang dulu tersimpan terbuka (sebelum 0.2.0) ikut disegel. */
export async function openSealed(): Promise<void> {
  if (!vault) return;
  const keys = Array.from({ length: localStorage.length }, (_, i) => localStorage.key(i)!).filter((k) => k.startsWith(PREFIX) && !/\|(files|server)$/.test(k));
  for (const key of keys) {
    const raw = localStorage.getItem(key);
    if (raw === null || opened.has(key)) continue;
    const files = localStorage.getItem(`${key}|files`);
    if (!raw.startsWith(SEALED)) {
      if (!parse(raw)?.meta.protect?.encrypt) continue;
      opened.set(key, raw);
      try { openedFiles.set(key, JSON.parse(files ?? "[]") as Upload[]); } catch { openedFiles.set(key, []); }
      void sealLater(key);
      continue;
    }
    try {
      const text = await vault.open(raw.slice(SEALED.length));
      const list = files?.startsWith(SEALED) ? JSON.parse(await vault.open(files.slice(SEALED.length))) as Upload[] : [];
      // Dibuang atau ditulis lagi selama dibuka.
      if (opened.has(key) || localStorage.getItem(key) !== raw) continue;
      opened.set(key, text);
      openedFiles.set(key, list);
      sealedNow.set(key, text);
      sealedNow.set(`${key}|files`, list);
      locked.delete(key);
    } catch { locked.add(key); }
    changed(idOf(key));
  }
}

/** Segel isi terbaru, satu per satu untuk tiap draft. */
function sealLater(key: string): Promise<void> {
  const job = (sealing.get(key) ?? Promise.resolve()).then(() => seal(key));
  sealing.set(key, job);
  return job.finally(() => { if (sealing.get(key) === job) sealing.delete(key); });
}

async function seal(key: string) {
  const text = opened.get(key);
  const files = openedFiles.get(key) ?? [];
  if (text === undefined || !vault) return;
  /** Simpan satu bagian. Kalau gagal, jangan tinggalkan versi lama yang masih terbuka. */
  const write = async (at: string, now: string | Upload[], plain: string) => {
    if (sealedNow.get(at) === now) return true;
    const sealed = await vault!.seal(plain).catch(() => null);
    if (!opened.has(key)) return true;
    if (sealed !== null && put(at, SEALED + sealed)) { sealedNow.set(at, now); return true; }
    if (!localStorage.getItem(at)?.startsWith(SEALED)) localStorage.removeItem(at);
    return false;
  };
  let filesOk = true;
  if (files.length) filesOk = await write(`${key}|files`, files, JSON.stringify(files));
  else if (opened.has(key)) { localStorage.removeItem(`${key}|files`); sealedNow.delete(`${key}|files`); }
  let ok = await write(key, text, text);
  if (!ok && filesOk && files.length && opened.has(key)) {
    // Tulisan lebih penting daripada lampiran.
    localStorage.removeItem(`${key}|files`);
    sealedNow.delete(`${key}|files`);
    filesOk = false;
    ok = await write(key, text, text);
  }
  if (!opened.has(key)) return;
  const old = weak.get(key) ?? "ok";
  const now: SaveResult = !ok ? "memory" : filesOk ? "ok" : "noFiles";
  if (now === "ok") weak.delete(key); else weak.set(key, now);
  if (now !== old) changed(idOf(key));
}

function forgetSealed(key: string) {
  for (const m of [opened, openedFiles, weak]) m.delete(key);
  sealedNow.delete(key);
  sealedNow.delete(`${key}|files`);
  locked.delete(key);
}

/** Hasil simpan yang terakhir diketahui. Penyegelan selesai sesaat setelah `saveDraft`. */
export const draftResult = (account: string, id: string): SaveResult => {
  const key = base(account, id);
  return weak.get(key) ?? (memory.has(key) ? "memory" : memoryFiles.has(key) ? "noFiles" : "ok");
};

/** Tunggu sampai draft benar-benar tersimpan. */
export async function draftSettled(account: string, id: string): Promise<SaveResult> {
  await sealing.get(base(account, id));
  return draftResult(account, id);
}

const listeners = new Set<(id: string) => void>();
const changed = (id: string) => listeners.forEach((f) => f(id));

export function onDraftsChanged(f: (id: string) => void): () => void {
  listeners.add(f);
  return () => { listeners.delete(f); };
}

export const newDraftId = () => `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;

function put(key: string, value: string): boolean {
  try { localStorage.setItem(key, value); return true; } catch { return false; }
}

function putFiles(key: string, files: Upload[]): boolean {
  if (files.length === 0) {
    localStorage.removeItem(`${key}|files`);
    memoryFiles.delete(key);
    writtenFiles.delete(key);
    return true;
  }
  if (writtenFiles.get(key) !== files) {
    writtenFiles.set(key, files);
    if (put(`${key}|files`, JSON.stringify(files))) memoryFiles.delete(key);
    else {
      localStorage.removeItem(`${key}|files`);
      memoryFiles.set(key, files);
    }
  }
  return !memoryFiles.has(key);
}

export function saveDraft(account: string, id: string, d: Draft): SaveResult {
  const key = base(account, id);
  const { id: _id, account: _account, html, files = [], saved: _saved, missingFiles = [], ...rest } = d;
  // Lampiran yang dulu tidak muat tetap dicatat, supaya peringatannya muncul lagi sampai dilampirkan ulang.
  const fileNames = [...new Set([...files.map((f) => f.name), ...missingFiles])];
  const meta: Meta = { ...rest, savedAt: new Date().toISOString(), ...(fileNames.length ? { fileNames } : {}) };
  const value = `${JSON.stringify(meta)}\n${html}`;
  if (vault && d.protect?.encrypt) {
    for (const m of [memory, memoryFiles, writtenFiles]) m.delete(key);
    opened.set(key, value);
    openedFiles.set(key, files);
    void sealLater(key);
    writeServerId(key, true);
    changed(id);
    return weak.get(key) ?? "ok";
  }
  forgetSealed(key);
  let filesOk = putFiles(key, files);
  let ok = put(key, value);
  if (!ok && files.length && filesOk) {
    // Tulisan lebih penting daripada lampiran: berkasnya masih ada di komputer pengguna.
    localStorage.removeItem(`${key}|files`);
    memoryFiles.set(key, files);
    filesOk = false;
    ok = put(key, value);
  }
  if (ok) memory.delete(key); else memory.set(key, value);
  writeServerId(key, ok && filesOk);
  changed(id);
  return !ok ? "memory" : filesOk ? "ok" : "noFiles";
}

/**
 * Id server hanya dicatat permanen bila draft lokalnya lengkap. Kalau tidak, setelah Lettra dibuka lagi
 * isi lokal yang lebih lama atau tanpa lampiran akan menimpa draft lengkap di server.
 */
function writeServerId(key: string, complete: boolean) {
  const id = serverIds.get(key) ?? localStorage.getItem(`${key}|server`);
  if (!id) return;
  serverIds.set(key, id);
  if (complete) put(`${key}|server`, id); else localStorage.removeItem(`${key}|server`);
}

const rawOf = (key: string) => opened.get(key) ?? memory.get(key) ?? localStorage.getItem(key);

function parse(raw: string): { meta: Meta; html: string } | null {
  const cut = raw.indexOf("\n");
  try { return { meta: JSON.parse(raw.slice(0, cut)) as Meta, html: raw.slice(cut + 1) }; } catch { return null; }
}

export function loadDraft(account: string, id: string): Draft | null {
  const key = base(account, id);
  const entry = parse(rawOf(key) ?? "");
  if (!entry) return null;
  const { savedAt: _savedAt, fileNames = [], ...rest } = entry.meta;
  let files = openedFiles.get(key) ?? memoryFiles.get(key);
  if (!files) {
    try { files = JSON.parse(localStorage.getItem(`${key}|files`) ?? "[]") as Upload[]; } catch { files = []; }
    if (files.length) writtenFiles.set(key, files);
  }
  const have = files.map((f) => f.name);
  const missingFiles = fileNames.filter((n) => !have.includes(n));
  return { ...rest, html: entry.html, files, id, saved: true, ...(missingFiles.length ? { missingFiles } : {}) };
}

export const serverIdOf = (account: string, id: string) => serverIds.get(base(account, id)) ?? localStorage.getItem(`${base(account, id)}|server`);

/** Draft semua akun ini, yang terakhir ditulis lebih dulu. */
export function listDrafts(accounts: string[]): DraftInfo[] {
  accounts.forEach(migrate);
  const keys = new Set([...memory.keys(), ...opened.keys()]);
  for (let i = 0; i < localStorage.length; i += 1) keys.add(localStorage.key(i)!);
  const out: DraftInfo[] = [];
  for (const account of accounts) {
    const prefix = base(account, "");
    for (const key of keys) {
      const id = key.slice(prefix.length);
      if (!key.startsWith(prefix) || id.includes("|")) continue;
      const entry = parse(rawOf(key) ?? "");
      if (entry) out.push({ id, account, to: entry.meta.to, subject: entry.meta.subject, savedAt: entry.meta.savedAt, unsaved: memory.has(key) || weak.get(key) === "memory" });
      else if (locked.has(key)) out.push({ id, account, to: "", subject: "", savedAt: "", unsaved: false, locked: true });
    }
  }
  return out.sort((a, b) => b.savedAt.localeCompare(a.savedAt));
}

function removeLocal(account: string, id: string) {
  const key = base(account, id);
  for (const k of [key, `${key}|files`, `${key}|server`]) localStorage.removeItem(k);
  for (const m of [memory, memoryFiles, serverIds, writtenFiles]) m.delete(key);
  forgetSealed(key);
  changed(id);
}

// ---------- draft di server ----------

/** Urusan server satu draft dijalankan berurutan: simpan yang belum selesai lalu buang tidak boleh saling mendahului. */
const chain = new Map<string, Promise<void>>();
function enqueue(key: string, job: () => Promise<void>): Promise<void> {
  const next = (chain.get(key) ?? Promise.resolve()).then(job).catch((e) => {
    // Tanpa koneksi draft tetap ada di komputer ini; dicoba lagi saat ditutup berikutnya.
    console.warn("draft server gagal:", e);
  });
  chain.set(key, next);
  return next.finally(() => { if (chain.get(key) === next) chain.delete(key); });
}

/** Salin draft ke folder Draft di server supaya muncul di klien lain. */
export function pushDraft(backend: Backend, id: string, payload: Omit<DraftPayload, "id">): Promise<void> {
  const { account } = backend;
  const key = base(account, id);
  return enqueue(key, async () => {
    if (rawOf(key) === null) return;
    const saved = await backend.saveDraft({ ...payload, id: serverIdOf(account, id) });
    // Sementara itu emailnya sudah terkirim atau dibuang.
    if (rawOf(key) === null) return backend.discardDraft(saved);
    serverIds.set(key, saved);
    writeServerId(key, !memory.has(key) && !memoryFiles.has(key));
  });
}

/** Buang salinan di server saja, misalnya karena emailnya sekarang akan dienkripsi. Draft di komputer ini tetap ada. */
export function dropServerCopy(backend: Backend, id: string): Promise<void> {
  const key = base(backend.account, id);
  return enqueue(key, async () => {
    const server = serverIdOf(backend.account, id);
    if (!server) return;
    await backend.discardDraft(server);
    serverIds.delete(key);
    localStorage.removeItem(`${key}|server`);
  });
}

/** Buang satu draft, di sini dan di server. Mengembalikan isinya supaya bisa diurungkan. */
export function dropDraft(backend: Backend, id: string): Draft | null {
  const { account } = backend;
  const old = loadDraft(account, id);
  const server = serverIdOf(account, id);
  removeLocal(account, id);
  if (server) void enqueue(base(account, id), () => backend.discardDraft(server));
  return old;
}

// ---------- format lama ----------

/** Ada tulisan pengguna, bukan cuma tanda tangan atau kutipan. */
function hasText(d: Draft): boolean {
  if ([d.to, d.cc, d.bcc, d.subject].some((x) => x?.trim())) return true;
  const el = new DOMParser().parseFromString(d.html ?? "", "text/html").body;
  el.querySelectorAll("[data-signature]").forEach((x) => x.remove());
  return !!el.textContent?.trim() || !!el.querySelector("img");
}

/** Dulu hanya ada satu draft per akun. Kunci lama baru dihapus setelah isinya tersimpan di tempat baru. */
function migrate(account: string) {
  const raw = localStorage.getItem(oldKey(account));
  if (raw === null) return;
  let old: Draft;
  try { old = JSON.parse(raw) as Draft; } catch { return; }
  const server = localStorage.getItem(oldServerKey(account));
  if (old && typeof old === "object" && hasText(old)) {
    const id = newDraftId();
    const key = base(account, id);
    if (server) serverIds.set(key, server);
    const d: Draft = { ...old, to: old.to ?? "", cc: old.cc ?? "", subject: old.subject ?? "", html: old.html ?? "", inReplyTo: old.inReplyTo ?? null };
    if (saveDraft(account, id, d) !== "ok") {
      // Dua salinan tidak muat bersamaan: kosongkan tempat lama dulu, kembalikan kalau tetap gagal.
      localStorage.removeItem(oldKey(account));
      if (saveDraft(account, id, d) !== "ok") {
        put(oldKey(account), raw);
        removeLocal(account, id);
        return;
      }
    }
  }
  localStorage.removeItem(oldKey(account));
  localStorage.removeItem(oldServerKey(account));
}
