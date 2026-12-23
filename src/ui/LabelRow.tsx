import { useState } from "react";
import { IconBookmark, IconDots } from "@tabler/icons-react";
import type { LabelDef } from "../data/backend";
import { t } from "../i18n";
import { errorText } from "../locales/errors";
import { LabelColors } from "./LabelMenu";

/** Satu baris label email di sidebar, dengan menu ubah dan hapus seperti baris folder. */
export function LabelRow({ label, active, onOpen, onSave, onDelete }: {
  label: LabelDef;
  active: boolean;
  onOpen: () => void;
  onSave: (name: string, color: string) => Promise<void>;
  onDelete: () => Promise<void>;
}) {
  const [mode, setMode] = useState<"idle" | "menu" | "edit" | "confirm">("idle");
  const [name, setName] = useState(label.name);
  const [color, setColor] = useState(label.color);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  // Tombol menu dipasang ulang setelah formulir ditutup, lalu mengambil fokus kembali.
  const [refocus, setRefocus] = useState(false);

  function show(next: typeof mode) {
    setMode(next);
    setError("");
    setName(label.name);
    setColor(label.color);
    if (next === "edit") setRefocus(true);
  }

  async function run(work: () => Promise<void>) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await work();
      setMode("idle");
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
          <button className="link danger" disabled={busy} onClick={() => void run(onDelete)}>{t("Ya, hapus")}</button>
          <button autoFocus className="link" disabled={busy} onClick={() => show("idle")}>{t("Batal")}</button>
          {error && <p className="error" role="alert">{error}</p>}
        </div>
      )}
    </div>
  );
}
