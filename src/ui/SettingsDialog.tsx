import { useEffect, useRef, useState } from "react";
import { IconBell, IconInfoCircle, IconPencil, IconUser, IconX } from "@tabler/icons-react";
import type { Backend } from "../data/backend";

type Section = "akun" | "tanda-tangan" | "notifikasi" | "tentang";

const SECTIONS: { id: Section; label: string; icon: typeof IconUser }[] = [
  { id: "akun", label: "Akun", icon: IconUser },
  { id: "tanda-tangan", label: "Tanda tangan", icon: IconPencil },
  { id: "notifikasi", label: "Notifikasi", icon: IconBell },
  { id: "tentang", label: "Tentang", icon: IconInfoCircle },
];

const REPO = "https://github.com/afatyoo/Lettra";
const SIGNATURE_MAX = 500;

export function SettingsDialog({ backend, signature, onSignatureSaved, onLogout, onClose }: {
  backend: Backend;
  signature: string;
  onSignatureSaved: (value: string) => void;
  onLogout: () => void;
  onClose: () => void;
}) {
  const [section, setSection] = useState<Section>("akun");
  const [draft, setDraft] = useState(signature);
  const [error, setError] = useState("");
  const [saved, setSaved] = useState(false);
  const [confirmLogout, setConfirmLogout] = useState(false);
  const [version, setVersion] = useState("");
  const dialog = useRef<HTMLDivElement>(null);

  useEffect(() => {
    dialog.current?.focus();
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    if (section === "tentang" && !version) backend.version().then(setVersion).catch(() => setVersion("tidak diketahui"));
  }, [section, version, backend]);

  async function save() {
    setError("");
    setSaved(false);
    try {
      await backend.setSetting("signature", draft);
      onSignatureSaved(draft);
      setSaved(true);
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <div className="overlay" data-testid="settings-overlay" onClick={onClose}>
      <div ref={dialog} className="dialog" role="dialog" aria-modal="true" aria-label="Pengaturan" tabIndex={-1} onClick={(e) => e.stopPropagation()}>
        <aside className="dialog-nav">
          <h2>Pengaturan</h2>
          <div role="tablist" aria-orientation="vertical">
            {SECTIONS.map(({ id, label, icon: Icon }) => (
              <button key={id} role="tab" aria-selected={section === id} className={`nav-item ${section === id ? "active" : ""}`}
                onClick={() => { setSection(id); setError(""); setSaved(false); }}>
                <Icon size={17} /> <span>{label}</span>
              </button>
            ))}
          </div>
        </aside>

        <div className="dialog-main">
          <button className="icon-btn dialog-close" aria-label="Tutup" onClick={onClose}><IconX size={16} /></button>

          {section === "akun" && (
            <section role="tabpanel" aria-label="Akun">
              <h3>Akun</h3>
              <dl className="facts">
                <dt>Email</dt><dd>{backend.account}</dd>
                <dt>Server</dt><dd>{backend.server ?? "Mode contoh"}</dd>
              </dl>
              {backend.live && (
                confirmLogout ? (
                  <div className="confirm-row">
                    <p className="note">Cache email di komputer ini akan dihapus. Email yang belum terkirim ikut hilang.</p>
                    <button className="btn-danger" onClick={onLogout}>Ya, keluar</button>
                    <button className="btn-line" onClick={() => setConfirmLogout(false)}>Batal</button>
                  </div>
                ) : (
                  <button className="btn-line" onClick={() => setConfirmLogout(true)}>Keluar</button>
                )
              )}
            </section>
          )}

          {section === "tanda-tangan" && (
            <section role="tabpanel" aria-label="Tanda tangan">
              <h3>Tanda tangan</h3>
              <p className="note">Ditempel otomatis di email baru, balasan, dan teruskan.</p>
              <textarea value={draft} maxLength={SIGNATURE_MAX} rows={6} aria-label="Isi tanda tangan"
                placeholder={"Nama lengkap\nJabatan · Kantor"} onChange={(e) => { setDraft(e.target.value); setSaved(false); }} />
              <p className="note">{draft.length}/{SIGNATURE_MAX} karakter</p>
              {error && <p className="error" role="alert">{error}</p>}
              <div className="row">
                <button className="btn-dark inline" onClick={save}>Simpan</button>
                <button className="btn-line inline" onClick={() => { setDraft(""); setSaved(false); }}>Kosongkan</button>
                {saved && <span className="note" role="status">Tersimpan</span>}
              </div>
            </section>
          )}

          {section === "notifikasi" && (
            <section role="tabpanel" aria-label="Notifikasi">
              <h3>Notifikasi</h3>
              <p className="note">Lettra menampilkan notifikasi untuk email baru di Kotak Masuk. Izin notifikasi diatur oleh sistem operasi, bukan oleh aplikasi ini.</p>
              {error && <p className="error" role="alert">{error}</p>}
              <button className="btn-line inline" onClick={() => backend.openNotificationSettings().catch((e) => setError(String(e)))}>
                Buka pengaturan notifikasi
              </button>
            </section>
          )}

          {section === "tentang" && (
            <section role="tabpanel" aria-label="Tentang">
              <h3>Tentang Lettra</h3>
              <dl className="facts">
                <dt>Versi</dt><dd>{version || "…"}</dd>
                <dt>Lisensi</dt><dd>MIT</dd>
                <dt>Kode</dt>
                <dd><button className="link" onClick={() => backend.openLink(REPO).catch((e) => setError(String(e)))}>github.com/afatyoo/Lettra</button></dd>
              </dl>
              {error && <p className="error" role="alert">{error}</p>}
            </section>
          )}
        </div>
      </div>
    </div>
  );
}
