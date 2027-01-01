import { useEffect, useState } from "react";
import { LABEL_COLORS, readableTextColor } from "./labels";
import type { LabelDef } from "../data/backend";
import { t } from "../i18n";

export function LabelColors({ value, onChange }: { value: string; onChange: (color: string) => void }) {
  return (
    <div className="label-colors">
      {LABEL_COLORS.map((c) => (
        <button key={c} className={`swatch ${c === value ? "on" : ""}`} style={{ background: c }}
          aria-label={t("Warna {c}", { c })} aria-pressed={c === value} onClick={() => onChange(c)} />
      ))}
    </div>
  );
}

export function LabelMenu({ labels, selected, canPick = true, onToggle, onCreate, onClose }: {
  labels: LabelDef[];
  selected: string[];
  /** Mati bila tidak ada email yang dikenai (dibuka dari tombol "Label baru" di sidebar). */
  canPick?: boolean;
  onToggle: (slug: string, value: boolean) => void;
  onCreate: (name: string, color: string) => Promise<void>;
  onClose: () => void;
}) {
  const [name, setName] = useState("");
  const [color, setColor] = useState(LABEL_COLORS[0]);
  const [creating, setCreating] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  async function simpan() {
    if (!name.trim()) { setError(t("Nama label harus diisi")); return; }
    try {
      await onCreate(name, color);
      setName("");
      setCreating(false);
      setError("");
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <div className="label-menu" role="dialog" aria-label={t("Label")}>
      {labels.map((label) => (
        <label key={label.id} className="label-item">
          <input type="checkbox" disabled={!canPick} checked={selected.includes(label.id)}
            onChange={(e) => onToggle(label.id, e.target.checked)} />
          <span className="label-pill" style={{ background: label.color, color: readableTextColor(label.color) }}>{label.name}</span>
        </label>
      ))}
      {labels.length === 0 && <p className="note">{t("Belum ada label.")}</p>}
      {creating ? (
        <div className="label-new">
          <input autoFocus aria-label={t("Nama label baru")} value={name} onChange={(e) => { setName(e.target.value); setError(""); }} />
          <LabelColors value={color} onChange={setColor} />
          {error && <p className="error" role="alert">{error}</p>}
          <div className="row">
            <button className="btn-dark inline" onClick={() => void simpan()}>{t("Simpan")}</button>
            <button className="btn-line inline" onClick={() => { setCreating(false); setError(""); }}>{t("Batal")}</button>
          </div>
        </div>
      ) : (
        <button className="link" onClick={() => setCreating(true)}>{t("Label baru…")}</button>
      )}
      <button className="link" onClick={onClose}>{t("Tutup")}</button>
    </div>
  );
}
