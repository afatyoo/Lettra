import { useRef, useState } from "react";
import { IconBuildingSkyscraper, IconCheck, IconInbox, IconMail, IconX } from "@tabler/icons-react";
import { t } from "../i18n";
import { translateRust } from "../locales/errors";
import {
  addMailAccount, CERT_ERROR, discoverEws, fetchCert, normalizeEwsUrl, withEwsUrl, defaultPort, defaultSmtpPort, discoverMail, isDefaultPort, testMail,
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

/** Tombol untuk jenis akun selain JMAP. */
export function MailKinds({ onPick }: { onPick: (protocol: Protocol) => void }) {
  return (
    <>
      <p className="login-kinds-label">{t("Atau tambah akun dengan")}</p>
      <div className="login-kinds" role="group" aria-label={t("Jenis akun lain")}>
        <button type="button" onClick={() => onPick("imap")}><IconMail size={16} stroke={1.75} /><span>IMAP</span></button>
        <button type="button" onClick={() => onPick("pop3")}><IconInbox size={16} stroke={1.75} /><span>POP3</span></button>
        <button type="button" onClick={() => onPick("ews")}><IconBuildingSkyscraper size={16} stroke={1.75} /><span>Exchange</span></button>
      </div>
    </>
  );
}

/** `dialog`: dibuka di atas kotak surat untuk akun tambahan, bukan sebagai layar masuk. */
export function MailSetup({ onBack, onAdded, initialEmail = "", initialProtocol = "imap", dialog = false }: { dialog?: boolean; onBack: () => void; onAdded?: (a: AddedAccount) => void; initialEmail?: string; initialProtocol?: Protocol }) {
  const [email, setEmail] = useState(initialEmail);
  const [password, setPassword] = useState("");
  const [conf, setConf] = useState<MailConf | null>(null);
  const [source, setSource] = useState<Discovered["source"] | null>(null);
  const [busy, setBusy] = useState<"" | "find" | "test" | "add">("");
  const [error, setError] = useState("");
  const [result, setResult] = useState<TestResult | null>(null);
  const [ewsSource, setEwsSource] = useState<"autodiscover" | "guess" | "none" | null>(null);

  /** Naik tiap isian berubah: hasil tes yang masih berjalan untuk isian lama tidak dipakai. */
  const turn = useRef(0);
  const stale = () => { turn.current += 1; setResult(null); };
  const edit = (next: MailConf) => { setConf(next); stale(); };
  function changeEmail(next: string) {
    const follow = (s: ServerConf) => (s.username === email ? { ...s, username: next } : s);
    if (conf) edit({ ...conf, incoming: follow(conf.incoming), smtp: follow(conf.smtp) });
    setEmail(next); setError("");
  }

  async function find(e: React.FormEvent) {
    e.preventDefault();
    if (!email.includes("@")) { setError(t("Masukkan alamat email yang valid.")); return; }
    setBusy("find"); setError("");
    try {
      if (initialProtocol === "ews" && password) {
        const f = await discoverEws(email, password);
        setConf(f.conf); setEwsSource(f.source); setResult(null);
        return;
      }
      const d = await discoverMail(email);
      let next = d.conf;
      if (initialProtocol === "ews") {
        next = withEwsUrl({ ...next, protocol: "ews" }, `https://mail.${email.split("@")[1] ?? ""}/EWS/Exchange.asmx`);
      } else if (initialProtocol !== next.protocol) {
        next = { ...next, protocol: initialProtocol, incoming: { ...next.incoming, port: isDefaultPort(next.incoming.port) ? defaultPort(initialProtocol, next.incoming.security) : next.incoming.port } };
      }
      setConf(next); setSource(d.source); setResult(null);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }

  async function test(next = conf) {
    if (!next) return;
    if (!password) { setError(t("Password harus diisi")); return; }
    setBusy("test"); setError(""); setResult(null);
    const now = turn.current;
    try {
      const r = await testMail(next, password);
      if (turn.current === now) setResult(r);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }

  // Langsung dites lagi, supaya terlihat hasilnya dan server mana yang masih perlu diperiksa.
  const trust = (next: MailConf) => { edit(next); void test(next); };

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

  const setProtocol = (protocol: Protocol) => {
    if (!conf) return;
    if (protocol === "ews") {
      const domain = email.split("@")[1] ?? "";
      edit(withEwsUrl({ ...conf, protocol }, conf.ewsUrl || `https://mail.${domain}/EWS/Exchange.asmx`));
      return;
    }
    edit({
      ...conf, protocol,
      incoming: { ...conf.incoming, port: isDefaultPort(conf.incoming.port) ? defaultPort(protocol, conf.incoming.security) : conf.incoming.port },
    });
  };

  async function findEws() {
    if (!password) { setError(t("Password harus diisi")); return; }
    setBusy("find"); setError(""); setResult(null);
    try {
      const f = await discoverEws(email, password);
      setConf(f.conf);
      setEwsSource(f.source);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }
  const ok = result && !result.incoming && !result.smtp;

  return (
    <div className={dialog ? "overlay" : "login"} {...(dialog ? { role: "dialog", "aria-modal": true, "aria-label": t("Tambah akun") } : {})}>
      <form className={`login-card mail-setup${conf ? " wide" : ""}`} onSubmit={find}>
        <h1>{t(initialProtocol === "ews" ? "Akun Exchange" : initialProtocol === "pop3" ? "Akun POP3" : "Akun IMAP")}</h1>
        <p>{t("Untuk server email yang belum mendukung JMAP.")}</p>
        <div className="mail-creds">
        <label className="login-field"><span>{t("Alamat email")}</span>
          <input type="email" value={email} autoFocus onChange={(e) => changeEmail(e.target.value)} placeholder={t("nama@perusahaan.co.id")} />
        </label>
        <label className="login-field"><span>{t("Password")}</span>
          <input type="password" value={password} onChange={(e) => { setPassword(e.target.value); stale(); }} autoComplete="current-password" />
        </label>
        </div>
        {!conf && <button className="btn-dark" disabled={busy !== ""}>{busy === "find" ? t("Mencari pengaturan…") : t("Cari pengaturan server")}</button>}

        {conf && (
          <>
            {source && <p className="mail-source">{t(SOURCE[source])}</p>}
            <div className="mail-protocol" role="radiogroup" aria-label={t("Protokol penerimaan")}>
              {(["imap", "pop3", "ews"] as const).map((p) => (
                <button key={p} type="button" role="radio" aria-checked={conf.protocol === p} className={conf.protocol === p ? "on" : ""} onClick={() => setProtocol(p)}>
                  {p === "imap" ? "IMAP" : p === "pop3" ? "POP3" : "Exchange"}
                </button>
              ))}
            </div>
            {conf.protocol === "pop3" && <p className="mail-source">{t("POP3 hanya mengambil Kotak Masuk. Folder lain dan status baca tidak tersinkron.")}</p>}
            {conf.protocol === "ews" ? (
              <fieldset className="mail-server">
                <legend>{t("Server Exchange (EWS)")}</legend>
                <label className="login-field"><span>{t("Server Exchange atau alamat EWS")}</span>
                  <input value={conf.ewsUrl ?? ""} spellCheck={false} placeholder="mail.perusahaan.co.id"
                    onChange={(e) => edit(withEwsUrl(conf, e.target.value.trim()))}
                    onBlur={(e) => { const full = normalizeEwsUrl(e.target.value); if (full !== conf.ewsUrl) edit(withEwsUrl(conf, full)); }} />
                </label>
                <label className="login-field"><span>{t("Nama pengguna")}</span>
                  <input value={conf.incoming.username} spellCheck={false} autoComplete="username"
                    onChange={(e) => edit({ ...conf, incoming: { ...conf.incoming, username: e.target.value } })} />
                </label>
                <button type="button" className="link" disabled={busy !== ""} onClick={findEws}>
                  {busy === "find" ? t("Mencari pengaturan…") : t("Cari alamat EWS otomatis (Autodiscover)")}
                </button>
                {ewsSource && <p className="mail-source">{t(ewsSource === "autodiscover" ? "Alamat ditemukan lewat Autodiscover." : ewsSource === "guess" ? "Alamat tebakan ini berhasil login." : "Autodiscover tidak menemukan alamat. Isi alamat EWS dari admin server.")}</p>}
              </fieldset>
            ) : (
            <div className="mail-servers">
            <ServerFields legend={t("Server penerimaan")} value={conf.incoming}
              onChange={(incoming) => edit({ ...conf, incoming })}
              onSecurity={(security) => edit({ ...conf, incoming: { ...conf.incoming, security, port: isDefaultPort(conf.incoming.port) ? defaultPort(conf.protocol, security) : conf.incoming.port } })} />
            <ServerFields legend={t("Server pengiriman (SMTP)")} value={conf.smtp}
              onChange={(smtp) => edit({ ...conf, smtp })}
              onSecurity={(security) => edit({ ...conf, smtp: { ...conf.smtp, security, port: isDefaultPort(conf.smtp.port) ? defaultSmtpPort(security) : conf.smtp.port } })} />
            </div>
            )}

            {result && (
              <ul className="mail-result" aria-live="polite">
                <li className={result.incoming ? "bad" : "good"}>
                  {result.incoming ? <IconX size={14} /> : <IconCheck size={14} />}
                  <span>{conf.protocol === "ews" ? "Exchange" : conf.protocol.toUpperCase()}: {result.incoming ? translateRust(result.incoming) : t("berhasil masuk")}</span>
                </li>
                {result.incoming === CERT_ERROR && (
                  <CertTrust server={conf.incoming} kind={conf.protocol === "ews" ? "imap" : conf.protocol} onTrust={(der) => trust({ ...conf, incoming: { ...conf.incoming, pinnedCert: der } })} />
                )}
                {conf.protocol !== "ews" && <li className={result.smtp ? "bad" : "good"}>
                  {result.smtp ? <IconX size={14} /> : <IconCheck size={14} />}
                  <span>SMTP: {result.smtp ? translateRust(result.smtp) : t("berhasil masuk")}</span>
                </li>}
                {result.smtp === CERT_ERROR && (
                  <CertTrust server={conf.smtp} kind="smtp" onTrust={(der) => trust({ ...conf, smtp: { ...conf.smtp, pinnedCert: der } })} />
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
              : <button type="button" className="btn-dark" disabled={busy !== ""} onClick={() => void test()}>{busy === "test" ? t("Mengetes koneksi…") : t("Tes koneksi")}</button>}
          </>
        )}
        {error && <p className="error" role="alert">{error}</p>}
        <button type="button" className="link mail-back" onClick={onBack}>{dialog ? t("Kembali") : t("Kembali ke login JMAP")}</button>
      </form>
    </div>
  );
}
