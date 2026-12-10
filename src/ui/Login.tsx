import { useState } from "react";
import { IconBuildingSkyscraper, IconInbox, IconMail } from "@tabler/icons-react";
import { LettraMark } from "./LettraMark";
import { setLang, t, useLang } from "../i18n";
import { MailSetup } from "./MailSetup";
import type { AddedAccount, Protocol } from "../data/mailSetup";

export function Login({ onLogin, onDemo, onMailAdded, initialError }: {
  initialError?: string;
  onMailAdded?: (a: AddedAccount) => void;
  onLogin: (email: string, server: string | null) => Promise<void>;
  onDemo: () => void;
}) {
  const [email, setEmail] = useState(import.meta.env.DEV ? "uji@lettra.test" : "");
  const [server, setServer] = useState(import.meta.env.DEV ? "http://127.0.0.1:8080" : "");
  const [manual, setManual] = useState(import.meta.env.DEV);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(initialError ?? "");
  const [imap, setImap] = useState<Protocol | null>(null);
  const lang = useLang();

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

  if (imap) return <MailSetup initialEmail={import.meta.env.DEV ? "" : email} initialProtocol={imap} onBack={() => setImap(null)} onAdded={onMailAdded} />;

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
        <p className="login-kinds-label">{t("Atau tambah akun dengan")}</p>
        <div className="login-kinds" role="group" aria-label={t("Jenis akun lain")}>
          <button type="button" onClick={() => setImap("imap")}><IconMail size={16} stroke={1.75} /><span>IMAP</span></button>
          <button type="button" onClick={() => setImap("pop3")}><IconInbox size={16} stroke={1.75} /><span>POP3</span></button>
          <button type="button" onClick={() => setImap("ews")}><IconBuildingSkyscraper size={16} stroke={1.75} /><span>Exchange</span></button>
        </div>
        <div className="login-lang" role="group" aria-label="Language / Bahasa">
          <button type="button" aria-pressed={lang === "en"} className={lang === "en" ? "on" : ""} onClick={() => setLang("en")}>English</button>
          <button type="button" aria-pressed={lang === "id"} className={lang === "id" ? "on" : ""} onClick={() => setLang("id")}>Bahasa Indonesia</button>
        </div>
      </form>
    </div>
  );
}
