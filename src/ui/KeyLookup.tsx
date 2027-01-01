import { useEffect, useRef, useState } from "react";
import type { Backend, KeyFound } from "../data/backend";
import { t } from "../i18n";
import { errorText } from "../locales/errors";
import { fingerprintLabel } from "./Protection";

/** Kunci penerima yang ditemukan di domain emailnya. Baru dipakai setelah pengguna menyimpannya. */
export function KeyLookup({ backend, missing, onSaved }: {
  backend: Backend;
  /** Penerima tanpa kunci yang alamatnya sudah selesai diketik. */
  missing: string[];
  onSaved: () => void;
}) {
  const [found, setFound] = useState<Record<string, KeyFound>>({});
  const [busy, setBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const asked = useRef(new Set<string>());
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);

  async function ask(emails: string[]) {
    emails.forEach((e) => asked.current.add(e));
    setBusy(true);
    setError("");
    try {
      const list = await backend.cryptLookup!(emails);
      if (live.current) setFound((old) => ({ ...old, ...Object.fromEntries(list.map((f) => [f.email, f])) }));
    } catch (e) {
      if (live.current) setError(errorText(e));
    } finally {
      if (live.current) setBusy(false);
    }
  }
  const fresh = missing.filter((e) => !asked.current.has(e));
  useEffect(() => {
    if (busy || fresh.length === 0) return;
    const wait = setTimeout(() => void ask(fresh), 400);
    return () => clearTimeout(wait);
  }, [fresh.join(), busy]);

  async function save(f: KeyFound) {
    setSaving(true);
    setError("");
    try {
      await backend.cryptLookupSave!(f.email, f.key!.id);
      onSaved();
    } catch (e) {
      if (live.current) setError(errorText(e));
    } finally {
      if (live.current) setSaving(false);
    }
  }

  const shown = missing.flatMap((e) => (found[e] ? [found[e]] : []));
  const none = shown.filter((f) => !f.key && !f.problem).map((f) => f.email);
  const failed = shown.filter((f) => f.problem).map((f) => f.email);
  return (
    <div className="key-lookup" role="status">
      {shown.filter((f) => f.key).map((f) => (
        <div key={f.email} className="key-found">
          <div className="key-text">
            <b>{t("Ada kunci untuk {email}", { email: f.email })}</b>
            {f.changed && <span className="warn">{t("Hati-hati: kunci ini berbeda dari yang pernah Anda simpan untuk alamat ini. Tanyakan dulu ke pemiliknya.")}</span>}
            <small className="key-id">{fingerprintLabel(f.key!.id)}</small>
          </div>
          <button className="btn-line" disabled={saving} aria-label={t("Simpan dan pakai kunci {email}", { email: f.email })} onClick={() => void save(f)}>{t("Simpan dan pakai")}</button>
        </div>
      ))}
      {shown.some((f) => f.key) && <span>{t("Kunci ini diberikan oleh domain emailnya. Untuk isi yang sensitif, cocokkan dulu sidik jarinya dengan pemiliknya.")}</span>}
      {busy && <span>{t("Mencari kunci di domain penerima…")}</span>}
      {none.length > 0 && <span>{t("Domain penerima tidak punya kunci untuk {names}.", { names: none.join(", ") })}</span>}
      {failed.length > 0 && !busy && (
        <div className="key-found">
          <span>{t("Kunci untuk {names} belum bisa dicari sekarang.", { names: failed.join(", ") })}</span>
          <button className="btn-line" onClick={() => void ask(failed)}>{t("Coba lagi")}</button>
        </div>
      )}
      {error && <span className="error" role="alert">{error}</span>}
    </div>
  );
}
