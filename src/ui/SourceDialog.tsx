import { useEffect } from "react";
import type { EmailSource } from "../data/backend";
import { t } from "../i18n";

export function SourceDialog({ source, onClose }: { source: EmailSource; onClose: () => void }) {
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="overlay" onClick={onClose}>
      <div className="cal-dialog source" role="dialog" aria-modal="true" aria-label={t("Sumber email")} onClick={(e) => e.stopPropagation()}>
        <h3>{t("Sumber email")}</h3>
        <div className="source-headers-wrap">
          <table className="source-headers">
            <tbody>
            {source.headers.map((h, i) => (
              <tr key={`${h.name}-${i}`}><th>{h.name}</th><td>{h.value}</td></tr>
            ))}
            </tbody>
          </table>
        </div>
        {source.truncated && <p className="note">{t("Isi dipotong sampai 200.000 karakter pertama.")}</p>}
        <pre className="source-text">{source.text}</pre>
        <div className="cal-dialog-foot">
          <button className="btn-dark" onClick={onClose}>{t("Tutup")}</button>
        </div>
      </div>
    </div>
  );
}
