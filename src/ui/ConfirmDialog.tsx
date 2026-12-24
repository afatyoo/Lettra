import { useEffect } from "react";
import { t } from "../i18n";

export type Asking = { title: string; text: string; action: string; run: () => void };

/** Persetujuan sebelum tindakan yang tidak bisa diurungkan. Fokus awal di Batal, supaya Enter tidak langsung menghapus. */
export function ConfirmDialog({ title, text, action, run, onClose }: Asking & { onClose: () => void }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);
  return (
    <div className="overlay" onClick={onClose}>
      <div className="cal-dialog confirm-dialog" role="alertdialog" aria-modal="true" aria-label={title} onClick={(e) => e.stopPropagation()}>
        <h3>{title}</h3>
        <p className="note">{text}</p>
        <div className="cal-dialog-foot">
          <button className="btn-line" autoFocus onClick={onClose}>{t("Batal")}</button>
          <button className="btn-danger" onClick={() => { onClose(); run(); }}>{action}</button>
        </div>
      </div>
    </div>
  );
}
