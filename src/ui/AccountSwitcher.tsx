import { useEffect, useRef, useState } from "react";
import { IconCheck, IconChevronDown, IconPlus, IconSettings } from "@tabler/icons-react";
import type { AccountInfo, AccountSummary, Backend } from "../data/backend";
import { Avatar } from "./Reader";
import { MailKinds, MailSetup } from "./MailSetup";
import type { Protocol } from "../data/mailSetup";
import { t } from "../i18n";

/** Pemilih akun di bagian atas sidebar: ganti akun, tambah akun, kelola akun. */
export function AccountSwitcher({ backend, collapsed, onAccount, onManage }: {
  backend: Backend;
  collapsed: boolean;
  onAccount: (next: AccountInfo) => void;
  onManage: () => void;
}) {
  const [list, setList] = useState<AccountSummary[]>([]);
  const [open, setOpen] = useState(false);
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState("");
  const root = useRef<HTMLDivElement>(null);

  const load = () => { backend.accounts().then(setList).catch(() => {}); };
  useEffect(load, [backend]);
  useEffect(() => backend.subscribeAccounts(load), [backend]);

  useEffect(() => {
    if (!open) return;
    load();
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); setOpen(false); } };
    const onClick = (e: MouseEvent) => { if (root.current && !root.current.contains(e.target as Node)) setOpen(false); };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("mousedown", onClick);
    return () => { window.removeEventListener("keydown", onKey, true); window.removeEventListener("mousedown", onClick); };
  }, [open]);

  function pilih(email: string) {
    setOpen(false);
    if (email === backend.account) return;
    backend.switchAccount(email).then(onAccount).catch((e) => setError(String(e)));
  }

  const lainBelumDibaca = list.filter((a) => a.email !== backend.account).reduce((n, a) => n + a.unread, 0);

  return (
    <div className="account-switcher" ref={root}>
      <button className="account-current" aria-haspopup="menu" aria-expanded={open} title={backend.account}
        aria-label={t("Akun {account}", { account: backend.account })} onClick={() => setOpen(!open)}>
        <Avatar name={backend.account} size={collapsed ? 26 : 24} />
        {!collapsed && <span className="account-email">{backend.account}</span>}
        {!collapsed && lainBelumDibaca > 0 && <span className="count" aria-label={t("{lainBelumDibaca} belum dibaca di akun lain", { lainBelumDibaca })}>{lainBelumDibaca}</span>}
        {!collapsed && <IconChevronDown size={14} />}
      </button>
      {open && (
        <div className="account-menu" role="menu" aria-label={t("Akun")}>
          {list.map((a) => (
            <button key={a.email} role="menuitem" className="account-item" onClick={() => pilih(a.email)}>
              <Avatar name={a.email} size={22} />
              <span className="account-email">{a.email}</span>
              {a.unread > 0 && <span className="count">{a.unread}</span>}
              {a.email === backend.account && <IconCheck size={14} aria-label={t("Akun aktif")} />}
            </button>
          ))}
          <div className="account-sep" />
          <button role="menuitem" className="account-item" onClick={() => { setOpen(false); setError(""); setAdding(true); }}>
            <IconPlus size={15} /> <span>{t("Tambah akun…")}</span>
          </button>
          <button role="menuitem" className="account-item" onClick={() => { setOpen(false); onManage(); }}>
            <IconSettings size={15} /> <span>{t("Kelola akun…")}</span>
          </button>
        </div>
      )}
      {error && !adding && <p className="error" role="alert">{error}</p>}
      {adding && <AddAccountDialog backend={backend} onClose={() => setAdding(false)} onAdded={(a) => { setAdding(false); onAccount(a); }} />}
    </div>
  );
}

function AddAccountDialog({ backend, onClose, onAdded }: { backend: Backend; onClose: () => void; onAdded: (a: AccountInfo) => void }) {
  const [email, setEmail] = useState("");
  const [server, setServer] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [kind, setKind] = useState<Protocol | null>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (!email.includes("@")) { setError(t("Isi alamat email yang benar.")); return; }
    setBusy(true);
    setError("");
    try {
      onAdded(await backend.addAccount(email, server.trim() || undefined));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }

  if (kind) return <MailSetup dialog initialEmail={email} initialProtocol={kind} onBack={() => setKind(null)} onAdded={onAdded} />;

  return (
    <div className="overlay" onClick={onClose}>
      <form className="account-form" role="dialog" aria-modal="true" aria-label={t("Tambah akun")} onClick={(e) => e.stopPropagation()} onSubmit={submit}>
        <h3>{t("Tambah akun")}</h3>
        <label className="account-row"><span>{t("Email")}</span>
          <input type="email" autoFocus value={email} onChange={(e) => setEmail(e.target.value)} placeholder={t("nama@perusahaan.co.id")} />
        </label>
        <label className="account-row"><span>{t("Server")}</span>
          <input value={server} onChange={(e) => setServer(e.target.value)} placeholder={t("Kosongkan untuk deteksi otomatis")} />
        </label>
        {error && <p className="error" role="alert">{error}</p>}
        {busy && <p className="note">{t("Login dilanjutkan di browser.")}</p>}
        <div className="dialog-actions">
          <button type="button" className="btn-line" onClick={onClose}>{t("Batal")}</button>
          <button type="submit" className="btn-dark" disabled={busy}>{t("Masuk")}</button>
        </div>
        {backend.live && !busy && <MailKinds onPick={setKind} />}
      </form>
    </div>
  );
}
