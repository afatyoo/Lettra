import { useState } from "react";
import { IconCheck, IconX } from "@tabler/icons-react";
import { t } from "../i18n";
import { translateRust } from "../locales/errors";
import {
  addMailAccount, CERT_ERROR, fetchCert, defaultPort, defaultSmtpPort, discoverMail, isDefaultPort, testMail,
  type AddedAccount, type CertInfo,
  type Discovered, type MailConf, type Protocol, type Security, type ServerConf, type TestResult,
} from "../data/mailSetup";

const SOURCE: Record<Discovered["source"], string> = {
  autoconfig: "Pengaturan ditemukan dari server domain Anda.",
  ispdb: "Pengaturan ditemukan dari basis data penyedia email Thunderbird.",
  srv: "Pengaturan ditemukan dari DNS domain Anda.",
  guess: "Pengaturan tidak ditemukan. Ini tebakan, periksa lagi sebelum dites.",
};

function ServerFields({ legend, value, onChange, onSecurity }: {
  legend: string; value: ServerConf; onChange: (v: ServerConf) => void; onSecurity: (s: Security) => void;
}) {
  return (
    <fieldset className="mail-server">
      <legend>{legend}</legend>
      <label className="login-field"><span>{t("Server")}</span>
        <input value={value.host} onChange={(e) => onChange({ ...value, host: e.target.value, pinnedCert: undefined })} placeholder="mail.perusahaan.co.id" spellCheck={false} />
      </label>
      <div className="mail-row">
        <label className="login-field"><span>{t("Keamanan")}</span>
          <select value={value.security} onChange={(e) => onSecurity(e.target.value as Security)}>
            <option value="tls">{t("SSL/TLS")}</option>
            <option value="starttls">{t("STARTTLS")}</option>
            <option value="none">{t("Tanpa enkripsi")}</option>
          </select>
        </label>
        <label className="login-field port"><span>{t("Port")}</span>
          <input inputMode="numeric" value={value.port || ""} onChange={(e) => onChange({ ...value, port: Number(e.target.value.replace(/\D/g, "")) || 0 })} />
        </label>
      </div>
      <label className="login-field"><span>{t("Nama pengguna")}</span>
        <input value={value.username} onChange={(e) => onChange({ ...value, username: e.target.value })} spellCheck={false} autoComplete="username" />
      </label>
      {value.security === "none" && <p className="mail-warn" role="note">{t("Tanpa enkripsi, password dan email terkirim terbuka. Pakai hanya untuk server di jaringan sendiri.")}</p>}
    </fieldset>
  );
}

/** Sertifikat buatan sendiri: tunjukkan sidik jarinya, lalu pin bila pengguna percaya. */
function CertTrust({ server, kind, onTrust }: { server: ServerConf; kind: "imap" | "pop3" | "smtp"; onTrust: (der: string) => void }) {
  const [cert, setCert] = useState<CertInfo | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  if (!cert) {
    return (
      <div className="mail-cert">
        <button type="button" className="link" disabled={busy} onClick={() => {
          setBusy(true); setError("");
          fetchCert(server, kind).then(setCert).catch((e) => setError(String(e))).finally(() => setBusy(false));
        }}>{busy ? t("Mengambil sertifikat…") : t("Periksa sertifikat server ini")}</button>
        {error && <p className="error" role="alert">{error}</p>}
      </div>
    );
  }
  return (
    <div className="mail-cert">
      <p>{t("Sidik jari SHA-256. Cocokkan dengan admin server sebelum memercayainya:")}</p>
      <code>{cert.fingerprint}</code>
      <button type="button" className="btn-line" onClick={() => onTrust(cert.der)}>{t("Percayai sertifikat ini")}</button>
    </div>
  );
}

export function MailSetup({ onBack, onAdded, initialEmail = "" }: { onBack: () => void; onAdded?: (a: AddedAccount) => void; initialEmail?: string }) {
  const [email, setEmail] = useState(initialEmail);
  const [password, setPassword] = useState("");
  const [conf, setConf] = useState<MailConf | null>(null);
  const [source, setSource] = useState<Discovered["source"] | null>(null);
  const [busy, setBusy] = useState<"" | "find" | "test" | "add">("");
  const [error, setError] = useState("");
  const [result, setResult] = useState<TestResult | null>(null);

  const edit = (next: MailConf) => { setConf(next); setResult(null); };

  async function find(e: React.FormEvent) {
    e.preventDefault();
    if (!email.includes("@")) { setError(t("Masukkan alamat email yang valid.")); return; }
    setBusy("find"); setError("");
    try {
      const d = await discoverMail(email);
      setConf(d.conf); setSource(d.source); setResult(null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }

  async function test() {
    if (!conf) return;
    if (!password) { setError(t("Password harus diisi")); return; }
    setBusy("test"); setError(""); setResult(null);
    try {
      setResult(await testMail(conf, password));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }

  async function add() {
    if (!conf || !onAdded) return;
    setBusy("add"); setError("");
    try {
      onAdded(await addMailAccount(email, conf, password));
    } catch (err) {
      setError(String(err));
      setBusy("");
    }
  }

  const setProtocol = (protocol: Protocol) => conf && edit({
    ...conf, protocol,
    incoming: { ...conf.incoming, port: isDefaultPort(conf.incoming.port) ? defaultPort(protocol, conf.incoming.security) : conf.incoming.port },
  });
  const ok = result && !result.incoming && !result.smtp;

  return (
    <div className="login">
      <form className={`login-card mail-setup${conf ? " wide" : ""}`} onSubmit={find}>
        <h1>{t("Akun IMAP atau POP3")}</h1>
        <p>{t("Untuk server email yang belum mendukung JMAP.")}</p>
        <div className="mail-creds">
        <label className="login-field"><span>{t("Alamat email")}</span>
          <input type="email" value={email} autoFocus onChange={(e) => { setEmail(e.target.value); setError(""); }} placeholder={t("nama@perusahaan.co.id")} />
        </label>
        <label className="login-field"><span>{t("Password")}</span>
          <input type="password" value={password} onChange={(e) => { setPassword(e.target.value); setResult(null); }} autoComplete="current-password" />
        </label>
        </div>
        {!conf && <button className="btn-dark" disabled={busy !== ""}>{busy === "find" ? t("Mencari pengaturan…") : t("Cari pengaturan server")}</button>}

        {conf && (
          <>
            {source && <p className="mail-source">{t(SOURCE[source])}</p>}
            <div className="mail-protocol" role="radiogroup" aria-label={t("Protokol penerimaan")}>
              {(["imap", "pop3"] as const).map((p) => (
                <button key={p} type="button" role="radio" aria-checked={conf.protocol === p} className={conf.protocol === p ? "on" : ""} onClick={() => setProtocol(p)}>
                  {p === "imap" ? "IMAP" : "POP3"}
                </button>
              ))}
            </div>
            {conf.protocol === "pop3" && <p className="mail-source">{t("POP3 hanya mengambil Kotak Masuk. Folder lain dan status baca tidak tersinkron.")}</p>}
            <div className="mail-servers">
            <ServerFields legend={t("Server penerimaan")} value={conf.incoming}
              onChange={(incoming) => edit({ ...conf, incoming })}
              onSecurity={(security) => edit({ ...conf, incoming: { ...conf.incoming, security, port: isDefaultPort(conf.incoming.port) ? defaultPort(conf.protocol, security) : conf.incoming.port } })} />
            <ServerFields legend={t("Server pengiriman (SMTP)")} value={conf.smtp}
              onChange={(smtp) => edit({ ...conf, smtp })}
              onSecurity={(security) => edit({ ...conf, smtp: { ...conf.smtp, security, port: isDefaultPort(conf.smtp.port) ? defaultSmtpPort(security) : conf.smtp.port } })} />
            </div>

            {result && (
              <ul className="mail-result" aria-live="polite">
                <li className={result.incoming ? "bad" : "good"}>
                  {result.incoming ? <IconX size={14} /> : <IconCheck size={14} />}
                  <span>{conf.protocol.toUpperCase()}: {result.incoming ? translateRust(result.incoming) : t("berhasil masuk")}</span>
                </li>
                {result.incoming === CERT_ERROR && (
                  <CertTrust server={conf.incoming} kind={conf.protocol} onTrust={(der) => edit({ ...conf, incoming: { ...conf.incoming, pinnedCert: der } })} />
                )}
                <li className={result.smtp ? "bad" : "good"}>
                  {result.smtp ? <IconX size={14} /> : <IconCheck size={14} />}
                  <span>SMTP: {result.smtp ? translateRust(result.smtp) : t("berhasil masuk")}</span>
                </li>
                {result.smtp === CERT_ERROR && (
                  <CertTrust server={conf.smtp} kind="smtp" onTrust={(der) => edit({ ...conf, smtp: { ...conf.smtp, pinnedCert: der } })} />
                )}
              </ul>
            )}
            {conf.protocol === "pop3" && (
              <label className="mail-check">
                <input type="checkbox" checked={!!conf.popDelete} onChange={(e) => edit({ ...conf, popDelete: e.target.checked })} />
                <span>{t("Hapus email dari server setelah diunduh")}</span>
              </label>
            )}
            {ok && onAdded
              ? <button type="button" className="btn-dark" disabled={busy !== ""} onClick={add}>{busy === "add" ? t("Menambahkan akun…") : t("Tambah akun")}</button>
              : <button type="button" className="btn-dark" disabled={busy !== ""} onClick={test}>{busy === "test" ? t("Mengetes koneksi…") : t("Tes koneksi")}</button>}
          </>
        )}
        {error && <p className="error" role="alert">{error}</p>}
        <button type="button" className="link mail-back" onClick={onBack}>{t("Kembali ke login JMAP")}</button>
      </form>
    </div>
  );
}
