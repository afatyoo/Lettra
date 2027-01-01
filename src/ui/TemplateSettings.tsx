import { useEffect, useState } from "react";
import { IconPlus, IconTrash } from "@tabler/icons-react";
import type { Backend } from "../data/backend";
import { t } from "../i18n";
import { SignatureEditor } from "./SignatureEditor";
import { newTemplateId, parseTemplates, saveTemplates, type Template } from "./templates";

/** Kelola template balasan akun ini di Pengaturan. */
export function TemplateSettings({ backend }: { backend: Backend }) {
  const [list, setList] = useState<Template[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [id, setId] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState("");
  const [confirming, setConfirming] = useState(false);
  useEffect(() => setConfirming(false), [id]);
  useEffect(() => {
    // Sebelum terbaca, tombolnya mati: menyimpan daftar kosong akan menghapus semua template.
    backend.settings().then((s) => {
      const all = parseTemplates(s);
      setList(all); setId(all[0]?.id ?? null); setLoaded(true);
    }).catch((e) => setError(String(e)));
  }, [backend]);

  const current = list.find((x) => x.id === id);
  const edit = (patch: Partial<Template>) => { setSaved(false); setList((old) => old.map((x) => (x.id === id ? { ...x, ...patch } : x))); };
  function add() {
    let n = list.length + 1;
    while (list.some((x) => x.name === t("Template {n}", { n }))) n += 1;
    const x = { id: newTemplateId(), name: t("Template {n}", { n }), html: "" };
    setList([...list, x]); setId(x.id); setSaved(false);
  }
  async function store(next: Template[]) {
    setError(""); setSaved(false);
    try { await saveTemplates(backend, next); setSaved(true); return true; } catch (e) { setError(String(e)); return false; }
  }
  async function remove() {
    setConfirming(false);
    const next = list.filter((x) => x.id !== id);
    if (await store(next)) { setList(next); setId(next[0]?.id ?? null); }
  }

  return (
    <section role="tabpanel" aria-label={t("Template")}>
      <h3>{t("Template")}</h3>
      <p className="note">{t("Jawaban yang sering dipakai. Sisipkan lewat tombol Template di jendela tulis.")}</p>
      <div className="sig-lib">
        <div className="sig-list" role="listbox" aria-label={t("Daftar template")}>
          {list.map((x) => (
            <button key={x.id} role="option" aria-selected={x.id === id} className={x.id === id ? "on" : ""} onClick={() => setId(x.id)}>{x.name || t("(tanpa nama)")}</button>
          ))}
          {loaded && list.length === 0 && <p className="note">{t("Belum ada template.")}</p>}
          <div className="sig-list-foot">
            <button className="btn-line inline" disabled={!loaded} onClick={add}><IconPlus size={14} /> {t("Baru")}</button>
            <button className="btn-line inline" disabled={!current} onClick={() => setConfirming(true)}><IconTrash size={14} /> {t("Hapus")}</button>
          </div>
        </div>
        {current && (
          <div className="sig-edit">
            <div className="setting-row">
              <label htmlFor="template-name">{t("Nama")}</label>
              <input id="template-name" type="text" value={current.name} onChange={(e) => edit({ name: e.target.value })} />
            </div>
            <SignatureEditor key={current.id} value={current.html} onChange={(html) => edit({ html })}
              label={t("Isi template")} toolbarLabel={t("Format template")} />
          </div>
        )}
      </div>
      {confirming && current && (
        <div className="confirm-row">
          <p className="note">{t("Hapus template {name}? Ini tidak bisa dibatalkan.", { name: current.name || t("(tanpa nama)") })}</p>
          <button className="btn-danger" onClick={() => void remove()}>{t("Ya, hapus")}</button>
          <button className="btn-line" onClick={() => setConfirming(false)}>{t("Batal")}</button>
        </div>
      )}
      {error && <p className="error" role="alert">{error}</p>}
      <div className="row">
        <button className="btn-dark inline" disabled={!loaded} onClick={() => void store(list)}>{t("Simpan")}</button>
        {saved && <span className="note" role="status">{t("Tersimpan")}</span>}
      </div>
    </section>
  );
}
