import type { Backend, DraftPayload, Upload } from "../data/backend";
import type { Draft } from "./Composer";

// Draft lokal, satu entri per email yang sedang ditulis:
//   lettra.drafts.<akun>|<id>          baris pertama ringkasan (JSON), sisanya isi HTML
//   lettra.drafts.<akun>|<id>|files    lampiran, dipisah supaya tidak ditulis ulang tiap ketikan
//   lettra.drafts.<akun>|<id>|server   id draft di folder Draft server
// Yang tidak muat di localStorage ditahan di memori, jadi tidak hilang selama Lettra terbuka.

/** `ok`: aman walau Lettra ditutup. `noFiles`: lampirannya tidak muat. `memory`: isinya pun tidak muat. */
export type SaveResult = "ok" | "noFiles" | "memory";
type Meta = Omit<Draft, "id" | "account" | "html" | "files" | "saved" | "missingFiles"> & { savedAt: string; fileNames?: string[] };
export type DraftInfo = { id: string; account: string; to: string; subject: string; savedAt: string; /** Hanya ada di memori. */ unsaved: boolean };

const PREFIX = "lettra.drafts.";
const base = (account: string, id: string) => `${PREFIX}${account}|${id}`;
const oldKey = (account: string) => `lettra.draft.${account}`;
const oldServerKey = (account: string) => `lettra.draft.server.${account}`;

const memory = new Map<string, string>();
const memoryFiles = new Map<string, Upload[]>();
const serverIds = new Map<string, string>();
/** Daftar lampiran yang terakhir ditulis, supaya tidak ditulis lagi bila tidak berubah. */
const writtenFiles = new Map<string, Upload[]>();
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

const rawOf = (key: string) => memory.get(key) ?? localStorage.getItem(key);

function parse(raw: string): { meta: Meta; html: string } | null {
  const cut = raw.indexOf("\n");
  try { return { meta: JSON.parse(raw.slice(0, cut)) as Meta, html: raw.slice(cut + 1) }; } catch { return null; }
}

export function loadDraft(account: string, id: string): Draft | null {
  const key = base(account, id);
  const entry = parse(rawOf(key) ?? "");
  if (!entry) return null;
  const { savedAt: _savedAt, fileNames = [], ...rest } = entry.meta;
  let files = memoryFiles.get(key);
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
  const keys = new Set(memory.keys());
  for (let i = 0; i < localStorage.length; i += 1) keys.add(localStorage.key(i)!);
  const out: DraftInfo[] = [];
  for (const account of accounts) {
    const prefix = base(account, "");
    for (const key of keys) {
      const id = key.slice(prefix.length);
      if (!key.startsWith(prefix) || id.includes("|")) continue;
      const entry = parse(rawOf(key) ?? "");
      if (entry) out.push({ id, account, to: entry.meta.to, subject: entry.meta.subject, savedAt: entry.meta.savedAt, unsaved: memory.has(key) });
    }
  }
  return out.sort((a, b) => b.savedAt.localeCompare(a.savedAt));
}

function removeLocal(account: string, id: string) {
  const key = base(account, id);
  for (const k of [key, `${key}|files`, `${key}|server`]) localStorage.removeItem(k);
  for (const m of [memory, memoryFiles, serverIds, writtenFiles]) m.delete(key);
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
