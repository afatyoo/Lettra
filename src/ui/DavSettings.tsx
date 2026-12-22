import { useEffect, useState } from "react";
import type { Backend, DavStatus } from "../data/backend";
import { t } from "../i18n";
import { errorText } from "../locales/errors";

function hostOf(url: string | null): string {
  try { return url ? new URL(url).host : ""; } catch { return ""; }
}

/** Kalender dan kontak akun IMAP yang aktif: apa yang ditemukan, izin host lain, dan alamat manual. */
export function DavSettings({ backend, account }: { backend: Backend; account: string }) {
  const [status, setStatus] = useState<DavStatus | null>(null);
  const [open, setOpen] = useState(false);
  const [url, setUrl] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let live = true;
    setStatus(null); setOpen(false); setError("");
    if (typeof backend.davStatus === "function") backend.davStatus().then((s) => { if (live) setStatus(s); }).catch(() => {});
    return () => { live = false; };
  }, [backend, account]);

  if (!status) return null;
  const found = status.calendar || status.contacts;

  async function run(work: () => Promise<DavStatus>) {
    setBusy(true); setError("");
    try {
      const next = await work();
      setStatus(next);
      setPassword("");
      if (next.calendar || next.contacts) setOpen(false);
      else if (!next.ask && !next.refused) setError(t(next.url ? "Tidak ada kalender atau kontak di alamat itu. Periksa lagi alamat servernya." : "Tidak ada server kalender atau kontak yang ditemukan otomatis. Isi alamat servernya, tanyakan ke penyedia email kalau belum tahu."));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  function edit() {
    setUrl(status?.url ?? ""); setUsername(status?.username ?? ""); setPassword(""); setError(""); setOpen(true);
  }

  const line = (label: string, at: string | null) => <p className="note">{label}: {at ? hostOf(at) : t("tidak ditemukan")}</p>;
  return (
    <div className="dav-settings">
      <h4>{t("Kalender dan kontak")}</h4>
      <p className="note">{t("Lewat CalDAV dan CardDAV untuk {account}. Kontak bisa diubah, kalender baru bisa dibaca.", { account })}</p>
      {line(t("Kalender"), status.calendar)}
      {line(t("Kontak"), status.contacts)}
      {status.ask && (
        <div className="confirm-row">
          <p className="note">{t("Server ditemukan di {host}, di luar domain email ini. Password akun ini akan dikirim ke sana.", { host: hostOf(status.ask) })}</p>
          <button className="btn-line" disabled={busy} onClick={() => void run(() => backend.davAllow(status.ask!))}>{t("Izinkan {host}", { host: hostOf(status.ask) })}</button>
        </div>
      )}
      {status.refused && !found && <p className="note">{t("Server menolak password email. Beberapa penyedia butuh password aplikasi.")}</p>}
      {error && <p className="error" role="alert">{error}</p>}
      {busy && <p className="note" role="status">{t("Mencari dan mengambil data…")}</p>}
      {open ? (
        <form onSubmit={(e) => { e.preventDefault(); void run(() => backend.davConfigure(url, username, password || null)); }}>
          <div className="setting-row">
            <label htmlFor="dav-url">{t("Alamat server")}</label>
            <input id="dav-url" value={url} placeholder={t("Kosongkan untuk mencari otomatis")} autoCapitalize="none" spellCheck={false} onChange={(e) => setUrl(e.target.value)} />
          </div>
          <div className="setting-row">
            <label htmlFor="dav-user">{t("Nama pengguna")}</label>
            <input id="dav-user" value={username} placeholder={t("Sama dengan email")} autoCapitalize="none" spellCheck={false} autoComplete="off" onChange={(e) => setUsername(e.target.value)} />
          </div>
          {username.trim() && (
            <div className="setting-row">
              <label htmlFor="dav-pass">{t("Password")}</label>
              <input id="dav-pass" type="password" value={password} placeholder={status.username === username.trim() ? t("Tidak berubah") : ""} autoComplete="off" onChange={(e) => setPassword(e.target.value)} />
            </div>
          )}
          <div className="confirm-row">
            <button type="submit" className="btn-dark" disabled={busy}>{t("Simpan dan sambungkan")}</button>
            <button type="button" className="btn-line" disabled={busy} onClick={() => setOpen(false)}>{t("Batal")}</button>
          </div>
        </form>
      ) : (
        <button className="btn-line inline" disabled={busy} onClick={edit}>{found ? t("Ubah server") : t("Atur server")}</button>
      )}
    </div>
  );
}
