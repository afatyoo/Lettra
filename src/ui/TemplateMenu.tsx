import { useEffect, useState } from "react";
import type { Backend } from "../data/backend";
import { t } from "../i18n";
import { newTemplateId, parseTemplates, saveTemplates, type Template } from "./templates";

/** Panel template di jendela tulis: sisipkan, atau simpan tulisan sekarang sebagai template. */
export function TemplateMenu({ backend, onInsert, currentBody, onClose }: {
  backend: Backend; onInsert: (html: string) => void; currentBody: () => string; onClose: () => void;
}) {
  const [list, setList] = useState<Template[] | null>(null);
  const [name, setName] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [saved, setSaved] = useState("");
  useEffect(() => {
    backend.settings().then((s) => setList(parseTemplates(s))).catch((e) => { setList([]); setError(String(e)); });
  }, [backend]);

  async function add() {
    setError("");
    const html = currentBody();
    if (!html) { setError(t("Tulis dulu isi yang mau dijadikan template.")); return; }
    try {
      // Dibaca lagi supaya template yang baru diubah di Pengaturan tidak tertimpa.
      const now = parseTemplates(await backend.settings());
      const title = name?.trim() ?? "";
      setList(await saveTemplates(backend, [...now, { id: newTemplateId(), name: title, html }]));
      setName(null);
      setSaved(t("Template {name} disimpan.", { name: title }));
    } catch (e) { setError(String(e)); }
  }

  return (
    <div className="compose-panel" role="group" aria-label={t("Template")}
      onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } }}>
      <div className="compose-panel-row">
        {list?.map((x) => (
          <button key={x.id} type="button" className="btn-line" aria-label={t("Sisipkan template {name}", { name: x.name })}
            onMouseDown={(e) => e.preventDefault()} onClick={() => onInsert(x.html)}>{x.name}</button>
        ))}
        {list?.length === 0 && !error && <span className="note">{t("Belum ada template.")}</span>}
      </div>
      {name === null
        ? <button type="button" className="link" onClick={() => { setName(""); setSaved(""); }}>{t("Simpan tulisan ini sebagai template")}</button>
        : (
          <form className="compose-panel-row" onSubmit={(e) => { e.preventDefault(); void add(); }}>
            <input autoFocus value={name} aria-label={t("Nama template")} placeholder={t("Nama template")} onChange={(e) => setName(e.target.value)} />
            <button type="submit" className="btn-line">{t("Simpan")}</button>
            <button type="button" className="btn-line" onClick={() => { setName(null); setError(""); }}>{t("Batal")}</button>
          </form>
        )}
      {saved && <span className="note" role="status">{saved}</span>}
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  );
}
