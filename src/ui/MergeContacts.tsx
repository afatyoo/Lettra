import { useEffect, useState } from "react";
import { IconGitMerge } from "@tabler/icons-react";
import type { Backend, Contact } from "../data/backend";
import { t } from "../i18n";

/** Daftar kelompok menyusut setelah digabung, jadi pilihan diingat per isi kelompok, bukan per urutan. */
const groupKey = (group: Contact[]) => group.map((c) => c.id).join("|");

/** Dialog gabung kontak ganda: pilih kontak utama per kelompok, lalu gabungkan (dua langkah). */
export function MergeContacts({ backend, groups, onClose, onMerged }: {
  backend: Backend;
  groups: Contact[][];
  onClose: () => void;
  onMerged: () => void;
}) {
  const [primary, setPrimary] = useState<Record<string, string>>({});
  const [confirm, setConfirm] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  async function gabung(group: Contact[]) {
    const main = primary[groupKey(group)] ?? group[0].id;
    setBusy(true);
    setError("");
    try {
      await backend.mergeContacts(main, group.filter((c) => c.id !== main).map((c) => c.id));
      setConfirm(null);
      onMerged();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="overlay" onClick={onClose}>
      <div className="cal-dialog merge-dialog" role="dialog" aria-modal="true" aria-label={t("Gabungkan duplikat")} onClick={(e) => e.stopPropagation()}>
        <h3>{t("Gabungkan duplikat")}</h3>
        {groups.length === 0 && <div className="contacts-empty"><IconGitMerge size={26} stroke={1.4} /><p>{t("Tidak ada kontak ganda.")}</p></div>}
        {groups.map((group, index) => {
          const key = groupKey(group);
          const main = primary[key] ?? group[0].id;
          return (
            <div key={key} className="merge-group" role="radiogroup" aria-label={t("Kelompok {v0}", { v0: index + 1 })}>
              <p className="note">{t("Pilih kontak utama. Email dan telepon yang lain disatukan ke kontak ini.")}</p>
              <div className="merge-people">
                {group.map((c) => (
                  <label key={c.id} className={`merge-person ${main === c.id ? "on" : ""}`}>
                    <input type="radio" name={`utama-${index}`} checked={main === c.id} onChange={() => { setPrimary({ ...primary, [key]: c.id }); setConfirm(null); }} />
                    <b>{c.name || t("(tanpa nama)")}</b>
                    {c.emails.map((e) => <small key={e.value}>{e.value}</small>)}
                    {c.phones.map((p) => <small key={p.value}>{p.value}</small>)}
                    {c.organization && <small>{c.organization}</small>}
                  </label>
                ))}
              </div>
              <div className="cal-dialog-foot">
                {confirm === key ? (
                  <>
                    <span className="note">{group.length - 1} {" "}{t("kontak lain akan dihapus. Lanjut?")}</span>
                    <button className="btn-dark" disabled={busy} onClick={() => void gabung(group)}>{t("Ya, gabungkan")}</button>
                    <button className="btn-line" onClick={() => setConfirm(null)}>{t("Batal")}</button>
                  </>
                ) : (
                  <button className="btn-line" onClick={() => setConfirm(key)}>{t("Gabungkan")}</button>
                )}
              </div>
            </div>
          );
        })}
        {error && <p className="error" role="alert">{error}</p>}
        <div className="cal-dialog-foot">
          <span className="grow" />
          <button className="btn-dark" onClick={onClose}>{t("Tutup")}</button>
        </div>
      </div>
    </div>
  );
}
