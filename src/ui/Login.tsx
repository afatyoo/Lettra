import { useState } from "react";
import { LettraMark } from "./LettraMark";
import { t } from "../i18n";

export function Login({ onLogin, onDemo, initialError }: {
  initialError?: string;
  onLogin: (email: string, server: string | null) => Promise<void>;
  onDemo: () => void;
}) {
  const [email, setEmail] = useState(import.meta.env.DEV ? "uji@lettra.test" : "");
  const [server, setServer] = useState(import.meta.env.DEV ? "http://127.0.0.1:8080" : "");
  const [manual, setManual] = useState(import.meta.env.DEV);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(initialError ?? "");

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (!email.includes("@")) { setError(t("Masukkan alamat email yang valid.")); return; }
    setBusy(true);
    setError("");
    try {
      await onLogin(email, manual ? server : null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="login">
      <form className="login-card" onSubmit={submit}>
        <div className="logo"><LettraMark size={22} /></div>
        <h1>{t("Masuk ke Lettra")}</h1>
        <p>{t("Login dilanjutkan di browser.")}</p>
        <label className="login-field"><span>{t("Alamat email")}</span>
          <input type="email" value={email} onChange={(e) => { setEmail(e.target.value); setError(""); }} placeholder={t("nama@perusahaan.co.id")} autoFocus />
        </label>
        {manual ? (
          <label className="login-field"><span>{t("Alamat server")}</span>
            <input value={server} onChange={(e) => setServer(e.target.value)} placeholder={t("https://mail.perusahaan.co.id")} />
          </label>
        ) : (
          <button type="button" className="link" onClick={() => setManual(true)}>{t("Isi alamat server sendiri")}</button>
        )}
        {error && <p className="error" role="alert">{error}</p>}
        <button className="btn-dark" disabled={busy}>{busy ? t("Menunggu login di browser…") : t("Masuk")}</button>
        <div className="divider">{t("atau")}</div>
        <button type="button" className="btn-line" onClick={onDemo}>{t("Lihat dengan data contoh")}</button>
      </form>
    </div>
  );
}
