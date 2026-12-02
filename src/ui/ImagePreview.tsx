import { useEffect } from "react";
import type { Preview } from "../data/backend";

export function ImagePreview({ preview, name, onDownload, onClose }: {
  preview: Preview;
  name: string;
  onDownload: () => void;
  onClose: () => void;
}) {
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div className="overlay" onClick={onClose}>
      <div className="cal-dialog preview" role="dialog" aria-modal="true" aria-label={`Pratinjau ${name}`} onClick={(e) => e.stopPropagation()}>
        <h3>{name}</h3>
        {preview.kind === "image" && <img className="preview-image" src={preview.data} alt={name} />}
        {preview.kind === "text" && <pre className="preview-text">{preview.data}</pre>}
        {preview.kind === "none" && <p className="note">Jenis berkas ini belum bisa dipratinjau.</p>}
        <div className="cal-dialog-foot">
          <button className="btn-dark" onClick={onDownload}>Unduh</button>
          <button className="btn-line" onClick={onClose}>Tutup</button>
        </div>
      </div>
    </div>
  );
}
