import { useEffect, useState, useSyncExternalStore } from "react";
import type { Backend, Folder, PstFolder, PstProgress, PstResult } from "../data/backend";
import { translateRust } from "../locales/errors";
import { t } from "../i18n";

const importable = (f: PstFolder) => f.mail || f.kind === "contacts" || f.kind === "calendar" || f.kind === "tasks" || f.kind === "notes";
const KIND_NOTE: Record<string, string> = { contacts: "kontak", calendar: "kalender", tasks: "tugas", notes: "catatan" };

/** Impor berjalan terus di Rust walau layarnya ditutup, jadi keadaannya disimpan di luar komponen. `progress` null: sudah selesai. */
type Job = { path: string; folders: PstFolder[]; chosen: string[]; progress: PstProgress | null; result: PstResult | null; error: string };
let job: Job | null = null;
const watchers = new Set<() => void>();
const setJob = (next: Job | null) => { job = next; watchers.forEach((f) => f()); };
const watch = (f: () => void) => { watchers.add(f); return () => { watchers.delete(f); }; };

/** Impor email dari berkas Outlook .pst ke akun yang sedang aktif. */
export function PstImport({ backend }: { backend: Backend }) {
  const [path, setPath] = useState<string | null>(job?.path ?? null);
  const [folders, setFolders] = useState<PstFolder[]>(job?.folders ?? []);
  const [chosen, setChosen] = useState<Set<string>>(new Set(job?.chosen));
  const [scanning, setScanning] = useState(false);
  const live = useSyncExternalStore(watch, () => job);
  const progress = live?.progress ?? null;
  const result = live?.result ?? null;
  const busy = scanning || !!progress;
  const [scanError, setError] = useState("");
  const error = scanError || live?.error || "";
  // Hasil yang sudah terlihat tidak ditampilkan lagi saat layar ini dibuka berikutnya.
  useEffect(() => () => { if (job && !job.progress) job = null; }, []);
  /** auto = folder baru bernama otomatis; new = folder baru bernama pilihan; existing = folder yang ada. */
  const [mode, setMode] = useState<"auto" | "new" | "existing">("auto");
  const [newName, setNewName] = useState("");
  const [target, setTarget] = useState("");
  const [mailboxes, setMailboxes] = useState<Folder[]>([]);

  const pick = async () => {
    setError("");
    setJob(null);
    try {
      const p = await backend.pstPick();
      if (!p) return;
      setScanning(true);
      const list = await backend.pstScan(p);
      setPath(p);
      setFolders(list);
      setChosen(new Set(list.filter((f) => importable(f) && f.count > 0).map((f) => f.id)));
      backend.snapshot({ mailbox: null }, 1).then((snap) => {
        setMailboxes(snap.folders);
        setTarget((cur) => cur || snap.folders[0]?.id || "");
      }).catch(() => {});
    } catch (e) {
      setError(translateRust(String(e)));
    } finally {
      setScanning(false);
    }
  };

  const start = async () => {
    if (!path) return;
    setError("");
    const run: Job = {
      path, folders, chosen: [...chosen], result: null, error: "",
      progress: { done: 0, total: folders.filter((f) => chosen.has(f.id)).reduce((n, f) => n + f.count, 0), folder: "" },
    };
    setJob(run);
    try {
      const dest = mode === "existing" ? { target } : mode === "new" ? { newName: newName.trim() } : {};
      const done = await backend.pstImport(path, [...chosen], dest, (progress) => setJob({ ...run, progress }));
      setJob({ ...run, progress: null, result: done });
    } catch (e) {
      setJob({ ...run, progress: null, error: translateRust(String(e)) });
    }
  };

  const toggle = (id: string) => {
    const next = new Set(chosen);
    if (next.has(id)) next.delete(id); else next.add(id);
    setChosen(next);
  };

  const mail = folders.filter(importable);
  const hasMail = folders.some((f) => f.mail && chosen.has(f.id));
  const count = mail.filter((f) => chosen.has(f.id)).reduce((n, f) => n + f.count, 0);
  const persen = progress && progress.total ? Math.min(100, Math.round((progress.done / progress.total) * 100)) : 0;

  return (
    <div className="pst-import">
      <p className="note">{t("Pindahkan email dari berkas Outlook (.pst) ke akun ini. Email masuk ke folder baru bernama \"Impor <nama berkas> <tanggal>\" dengan susunan folder seperti di Outlook, jadi tidak tercampur dengan email yang sudah ada.")}</p>
      {error && <p className="error" role="alert">{error}</p>}
      <button className="btn-line inline" disabled={busy} onClick={pick}>{path ? t("Pilih berkas lain") : t("Pilih berkas .pst")}</button>
      {path && <p className="pst-path" title={path}>{path.split(/[\\/]/).pop()}</p>}

      {mail.length > 0 && (
        <fieldset className="pst-folders" disabled={busy}>
          <legend>{t("Folder yang diimpor")}</legend>
          {mail.map((f) => (
            <label key={f.id} style={{ paddingLeft: f.depth * 16 }}>
              <input type="checkbox" checked={chosen.has(f.id)} onChange={() => toggle(f.id)} />
              <span>{f.name}{f.kind && KIND_NOTE[f.kind] ? <span className="pst-kind"> ({t(KIND_NOTE[f.kind])})</span> : null}</span>
              <span className="pst-count">{f.count}</span>
            </label>
          ))}
          {folders.length > mail.length && <p className="note">{t("Jurnal belum ikut diimpor. Kontak masuk ke buku alamat, acara ke kalender utama, tugas ke Tugas, catatan ke Catatan.")}</p>}
        </fieldset>
      )}

      {path && mail.length === 0 && !busy && <p className="note">{t("Tidak ada folder email di berkas ini.")}</p>}

      {mail.length > 0 && hasMail && (
        <fieldset className="pst-dest" disabled={busy}>
          <legend>{t("Simpan di")}</legend>
          <label>
            <input type="radio" name="pst-dest" checked={mode === "auto"} onChange={() => setMode("auto")} />
            <span>{t("Folder baru otomatis")} <span className="pst-count">{t("Impor {f} <tanggal>", { f: (path ?? "").split(/[\\/]/).pop()?.replace(/\.pst$/i, "") ?? "" })}</span></span>
          </label>
          <label>
            <input type="radio" name="pst-dest" checked={mode === "new"} onChange={() => setMode("new")} />
            <span>{t("Folder baru dengan nama")}</span>
          </label>
          {mode === "new" && <input className="pst-input" aria-label={t("Nama folder baru")} value={newName} maxLength={100} placeholder={t("mis. Arsip Outlook")} onChange={(e) => setNewName(e.target.value)} />}
          <label>
            <input type="radio" name="pst-dest" checked={mode === "existing"} onChange={() => setMode("existing")} disabled={mailboxes.length === 0} />
            <span>{t("Folder yang sudah ada")}</span>
          </label>
          {mode === "existing" && (
            <select className="pst-input" aria-label={t("Folder tujuan")} value={target} onChange={(e) => setTarget(e.target.value)}>
              {mailboxes.map((m) => <option key={m.id} value={m.id}>{"\u00a0\u00a0".repeat(m.depth ?? 0)}{m.name}</option>)}
            </select>
          )}
          <p className="note">{t("Susunan folder dari Outlook dibuat di dalam folder tujuan.")}</p>
        </fieldset>
      )}

      {mail.length > 0 && !progress && (
        <button className="btn-dark inline" disabled={busy || count === 0 || (hasMail && ((mode === "new" && !newName.trim()) || (mode === "existing" && !target)))} onClick={start}>{t("Impor {n} item", { n: count })}</button>
      )}

      {progress && (
        <div className="quota" aria-live="polite">
          <div className="quota-head"><b>{progress.folder || t("Menyiapkan…")}</b><span>{t("{v0} dari {v1}", { v0: progress.done, v1: progress.total })}</span></div>
          <div className="quota-bar"><span style={{ width: `${persen}%` }} /></div>
          <button className="btn-line inline" onClick={() => backend.pstCancel()}>{t("Batal")}</button>
        </div>
      )}

      {result && (
        <p className={result.failed ? "error" : "note"} role="status">
          {result.cancelled ? t("Impor dibatalkan.") + " " : ""}
          {result.folder ? t("{n} email diimpor ke folder \"{f}\".", { n: result.imported, f: result.folder }) : t("{n} email diimpor.", { n: result.imported })}
          {result.failed > 0 && " " + t("{n} gagal.", { n: result.failed })}
          {(result.contacts ?? 0) > 0 && " " + t("{n} kontak masuk.", { n: result.contacts ?? 0 })}
          {(result.events ?? 0) > 0 && " " + t("{n} acara masuk.", { n: result.events ?? 0 })}
          {(result.tasks ?? 0) > 0 && " " + t("{n} tugas masuk.", { n: result.tasks ?? 0 })}
          {(result.notes ?? 0) > 0 && " " + t("{n} catatan masuk.", { n: result.notes ?? 0 })}
          {(result.duplicates ?? 0) > 0 && " " + t("{n} sudah ada, dilewati.", { n: result.duplicates ?? 0 })}
          {result.skipped > 0 && " " + t("{n} item jenis lain dilewati.", { n: result.skipped })}
          {result.error && <><br />{translateRust(result.error)}</>}
        </p>
      )}
    </div>
  );
}
