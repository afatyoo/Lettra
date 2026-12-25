import { useRef, useState } from "react";
import { IconBookmark, IconDots } from "@tabler/icons-react";
import type { LabelDef, LabelUse } from "../data/backend";
import { t } from "../i18n";
import { errorText } from "../locales/errors";
import { LabelColors } from "./LabelMenu";

/** Satu baris label email di sidebar, dengan menu ubah dan hapus seperti baris folder. */
export function LabelRow({ label, active, onOpen, onSave, onCheck, onDelete }: {
  label: LabelDef;
  active: boolean;
  onOpen: () => void;
  onSave: (name: string, color: string) => Promise<void>;
  /** Aturan yang memakai label ini. */
  onCheck: () => Promise<LabelUse>;
  onDelete: () => Promise<void>;
}) {
  const [mode, setMode] = useState<"idle" | "menu" | "edit" | "confirm">("idle");
  const [name, setName] = useState(label.name);
  const [color, setColor] = useState(label.color);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [used, setUsed] = useState<LabelUse | null>(null);
  const check = useRef<Promise<LabelUse> | null>(null);
  // Tombol menu dipasang ulang setelah formulir ditutup, lalu mengambil fokus kembali.
  const [refocus, setRefocus] = useState(false);

  function show(next: typeof mode) {
    setMode(next);
    setError("");
    setName(label.name);
    setColor(label.color);
    if (next === "edit") setRefocus(true);
    if (next === "confirm") { setUsed(null); ask().catch(() => {}); }
  }

  /** Tanyakan sekali per konfirmasi. Yang gagal ditanyakan lagi saat tombolnya ditekan. */
  function ask() {
    const p = onCheck();
    check.current = p;
    return p.then((u) => { if (check.current === p) setUsed(u); return u; }, (e) => { if (check.current === p) check.current = null; throw e; });
  }

  /** Label yang dipakai aturan tidak langsung terhapus kalau tombolnya ditekan sebelum peringatannya sempat tampil. */
  async function remove() {
    if (!used) {
      const found = await (check.current ?? ask());
      if (found.rules.length || found.foreign) { setUsed(found); return false; }
    }
    // Gagal di tengah jalan: aturannya mungkin sudah berubah, jadi peringatannya ditanyakan lagi.
    await onDelete().catch((e) => { ask().catch(() => {}); throw e; });
  }

  async function run(work: () => Promise<void | false>) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      if (await work() !== false) setMode("idle");
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  function save() {
    if (!name.trim()) { setError(t("Nama label harus diisi")); return; }
    void run(() => onSave(name.trim(), color));
  }

  function onEscape(e: React.KeyboardEvent) {
    if (e.key !== "Escape" || mode === "idle") return;
    e.stopPropagation();
    if (!busy) show("idle");
  }

  if (mode === "edit") {
    return (
      <div className="folder-edit" onKeyDown={onEscape}>
        <input autoFocus aria-label={t("Nama label")} value={name} readOnly={busy}
          onChange={(e) => { setName(e.target.value); setError(""); }}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); save(); } }} />
        {error && <p className="error" role="alert">{error}</p>}
        <LabelColors value={color} onChange={setColor} />
        <div className="folder-edit-actions">
          <button className="link" disabled={busy} onClick={save}>{t("Simpan")}</button>
          <button className="link" disabled={busy} onClick={() => show("idle")}>{t("Batal")}</button>
        </div>
      </div>
    );
  }

  return (
    <div className="folder-row label-row" onKeyDown={onEscape}>
      <button className={`nav-item ${active ? "active" : ""}`} title={label.name} onClick={onOpen}>
        <IconBookmark size={17} style={{ color: label.color }} /> <span>{label.name}</span>
      </button>
      <button autoFocus={refocus} className="folder-more icon-btn" aria-label={t("Menu label {name}", { name: label.name })} aria-expanded={mode !== "idle"}
        onClick={() => show(mode === "idle" ? "menu" : "idle")}>
        <IconDots size={15} />
      </button>
      {mode === "menu" && (
        <div className="folder-menu">
          <button className="link" onClick={() => show("edit")}>{t("Ubah nama dan warna")}</button>
          <button className="link" onClick={() => show("confirm")}>{t("Hapus")}</button>
        </div>
      )}
      {mode === "confirm" && (
        <div className="folder-menu">
          <span className="note">{t("Hapus label? Emailnya tetap ada.")}</span>
          {used && used.rules.length > 0 && <span className="note">{t("Dipakai {n} aturan: {names}. Tindakan labelnya ikut dihapus.", { n: used.rules.length, names: used.rules.join(", ") })}</span>}
          {used && used.off.length > 0 && <span className="note">{t("Dimatikan karena tidak punya tindakan lain: {names}.", { names: used.off.join(", ") })}</span>}
          {used?.foreign && <span className="note">{t("Skrip Sieve buatan tempat lain juga memasang label ini. Lettra tidak mengubah skrip itu.")}</span>}
          <button className="link danger" disabled={busy} onClick={() => void run(remove)}>{busy ? t("Menghapus…") : t("Ya, hapus")}</button>
          <button autoFocus className="link" disabled={busy} onClick={() => show("idle")}>{t("Batal")}</button>
          {error && <p className="error" role="alert">{error}</p>}
        </div>
      )}
    </div>
  );
}
