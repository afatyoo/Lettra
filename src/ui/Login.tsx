import { useState } from "react";
import { IconMail } from "@tabler/icons-react";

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
    if (!email.includes("@")) { setError("Masukkan alamat email yang valid."); return; }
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
        <div className="logo"><IconMail size={24} /></div>
        <h1>Masuk ke Lettra</h1>
        <p>Login dilanjutkan di browser.</p>
        <label className="login-field"><span>Alamat email</span>
          <input type="email" value={email} onChange={(e) => { setEmail(e.target.value); setError(""); }} placeholder="nama@perusahaan.co.id" autoFocus />
        </label>
        {manual ? (
          <label className="login-field"><span>Alamat server</span>
            <input value={server} onChange={(e) => setServer(e.target.value)} placeholder="https://mail.perusahaan.co.id" />
          </label>
        ) : (
          <button type="button" className="link" onClick={() => setManual(true)}>Isi alamat server sendiri</button>
        )}
        {error && <p className="error" role="alert">{error}</p>}
        <button className="btn-dark" disabled={busy}>{busy ? "Menunggu login di browser…" : "Masuk"}</button>
        <div className="divider">atau</div>
        <button type="button" className="btn-line" onClick={onDemo}>Lihat dengan data contoh</button>
      </form>
    </div>
  );
}
