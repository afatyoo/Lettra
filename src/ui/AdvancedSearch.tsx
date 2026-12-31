import { useEffect, useState } from "react";
import type { Folder, LabelDef } from "../data/backend";
import { formatSearch, type SearchFilter } from "./searchQuery";
import { t } from "../i18n";

/** `before:` tidak memuat harinya sendiri, sedangkan "Tanggal sampai" memuatnya, jadi bergeser sehari. */
function shiftDay(date: string | undefined, days: number): string | undefined {
  const at = Date.parse(`${date}T00:00:00Z`);
  return Number.isNaN(at) ? undefined : new Date(at + days * 86_400_000).toISOString().slice(0, 10);
}

export function AdvancedSearch({ initial, folders, labels, onApply, onClose }: {
  initial: SearchFilter;
  folders: Folder[];
  labels: LabelDef[];
  onApply: (query: string) => void;
  onClose: () => void;
}) {
  const [f, setF] = useState<SearchFilter>(initial);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const ubah = (patch: Partial<SearchFilter>) => setF((old) => ({ ...old, ...patch }));

  return (
    <div className="overlay" onClick={onClose}>
      <div className="cal-dialog" role="dialog" aria-modal="true" aria-label={t("Pencarian lanjutan")} onClick={(e) => e.stopPropagation()}>
        <h3>{t("Pencarian lanjutan")}</h3>
        <div className="cal-row">
          <div className="field"><label htmlFor="as-from">{t("Dari")}</label>
            <input id="as-from" value={f.from ?? ""} onChange={(e) => ubah({ from: e.target.value || undefined })} /></div>
          <div className="field"><label htmlFor="as-to">{t("Kepada")}</label>
            <input id="as-to" value={f.to ?? ""} onChange={(e) => ubah({ to: e.target.value || undefined })} /></div>
        </div>
        <div className="field"><label htmlFor="as-subject">{t("Subjek")}</label>
          <input id="as-subject" value={f.subject ?? ""} onChange={(e) => ubah({ subject: e.target.value || undefined })} /></div>
        <div className="field"><label htmlFor="as-text">{t("Kata")}</label>
          <input id="as-text" value={f.text} onChange={(e) => ubah({ text: e.target.value })} /></div>
        <div className="cal-row">
          <div className="field"><label htmlFor="as-folder">{t("Folder")}</label>
            <select id="as-folder" value={f.folder ?? ""} onChange={(e) => ubah({ folder: e.target.value || undefined })}>
              <option value="">{t("Semua folder")}</option>
              {folders.map((x) => <option key={x.id} value={x.role ?? x.name}>{x.name}</option>)}
            </select></div>
          <div className="field"><label htmlFor="as-label">{t("Label")}</label>
            <select id="as-label" value={f.label ?? ""} onChange={(e) => ubah({ label: e.target.value || undefined })}>
              <option value="">{t("Semua label")}</option>
              {labels.map((l) => <option key={l.id} value={l.id}>{l.name}</option>)}
            </select></div>
        </div>
        <div className="cal-row">
          <div className="field"><label htmlFor="as-after">{t("Tanggal dari")}</label>
            <input id="as-after" type="date" value={f.after ?? ""} onChange={(e) => ubah({ after: e.target.value || undefined })} /></div>
          <div className="field"><label htmlFor="as-before">{t("Tanggal sampai")}</label>
            <input id="as-before" type="date" value={shiftDay(f.before, -1) ?? ""} onChange={(e) => ubah({ before: shiftDay(e.target.value, 1) })} /></div>
        </div>
        <label className="cal-check"><input type="checkbox" checked={!!f.hasAttachment}
          onChange={(e) => ubah({ hasAttachment: e.target.checked })} /> {" "}{t("Ada lampiran")}</label>
        <label className="cal-check"><input type="checkbox" checked={!!f.unread}
          onChange={(e) => ubah({ unread: e.target.checked })} /> {" "}{t("Belum dibaca")}</label>
        <label className="cal-check"><input type="checkbox" checked={!!f.flagged}
          onChange={(e) => ubah({ flagged: e.target.checked })} /> {" "}{t("Berbintang")}</label>
        <div className="cal-dialog-foot">
          <button className="btn-dark" onClick={() => onApply(formatSearch(f))}>{t("Terapkan")}</button>
          <button className="btn-line" onClick={onClose}>{t("Batal")}</button>
        </div>
      </div>
    </div>
  );
}
