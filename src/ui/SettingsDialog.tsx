import { useEffect, useRef, useState } from "react";
import { IconBell, IconDatabase, IconFilter, IconInfoCircle, IconPencil, IconPlane, IconSend, IconSettings, IconUser, IconX } from "@tabler/icons-react";
import type { AccountInfo, AccountSummary, Backend, Capabilities, Folder, Identity, LabelDef, QuotaInfo, Rule, SieveState, Vacation } from "../data/backend";
import { RuleEditor } from "./RuleEditor";
import { formatBytes } from "./format";

type Section = "aturan" | "penyimpanan" | "umum" | "akun" | "tanda-tangan" | "mengirim" | "libur" | "privasi" | "notifikasi" | "tentang";

const SECTIONS: { id: Section; label: string; icon: typeof IconUser }[] = [
  { id: "umum", label: "Umum", icon: IconSettings },
  { id: "akun", label: "Akun", icon: IconUser },
  { id: "tanda-tangan", label: "Tanda tangan", icon: IconPencil },
  { id: "mengirim", label: "Mengirim", icon: IconSend },
  { id: "aturan", label: "Aturan", icon: IconFilter },
  { id: "penyimpanan", label: "Penyimpanan", icon: IconDatabase },
  { id: "privasi", label: "Privasi", icon: IconUser },
  { id: "libur", label: "Balasan otomatis", icon: IconPlane },
  { id: "notifikasi", label: "Notifikasi", icon: IconBell },
  { id: "tentang", label: "Tentang", icon: IconInfoCircle },
];

const REPO = "https://github.com/afatyoo/Lettra";
const SIGNATURE_MAX = 500;

export function SettingsDialog({ backend, signature, initialSection = "umum", onSignatureSaved, onAccount, onClose }: {
  backend: Backend;
  signature: string;
  initialSection?: Section;
  onSignatureSaved: (value: string) => void;
  /** Dipanggil setelah akun yang sedang dipilih keluar: akun berikutnya, atau null. */
  onAccount: (next: AccountInfo | null) => void;
  onClose: () => void;
}) {
  const [section, setSection] = useState<Section>(initialSection);
  const [accountList, setAccountList] = useState<AccountSummary[]>([]);
  const [draft, setDraft] = useState(signature);
  const [error, setError] = useState("");
  const [saved, setSaved] = useState(false);
  const [confirmLogout, setConfirmLogout] = useState<string | null>(null);
  const [version, setVersion] = useState("");
  const [caps, setCaps] = useState<Capabilities | null>(null);
  const [libur, setLibur] = useState<Vacation | null>(null);
  const [liburDraft, setLiburDraft] = useState<Vacation | null>(null);
  const [liburError, setLiburError] = useState("");
  const [liburSaved, setLiburSaved] = useState(false);
  const [liburBusy, setLiburBusy] = useState(false);
  const [identities, setIdentities] = useState<Identity[]>([]);
  const [identityId, setIdentityId] = useState("");
  const [identityName, setIdentityName] = useState("");
  const [hold, setHold] = useState(0);
  const [trusted, setTrusted] = useState<string[]>([]);
  const [umum, setUmum] = useState<Record<string, string>>({});
  const [autostart, setAutostart] = useState(false);
  const [sieve, setSieve] = useState<SieveState | null>(null);
  const [sieveRules, setSieveRules] = useState<Rule[]>([]);
  const [sieveFolders, setSieveFolders] = useState<Folder[]>([]);
  const [sieveLabels, setSieveLabels] = useState<LabelDef[]>([]);
  const [sieveDirty, setSieveDirty] = useState(false);
  const [sieveError, setSieveError] = useState("");
  const [sieveSaved, setSieveSaved] = useState(false);
  const [editing, setEditing] = useState<Rule | null>(null);
  const [askReplace, setAskReplace] = useState<string | null>(null);
  const [quotas, setQuotas] = useState<QuotaInfo[] | null>(null);
  const [quotaError, setQuotaError] = useState("");
  const dialog = useRef<HTMLDivElement>(null);

  const muatAkun = () => { backend.accounts().then(setAccountList).catch((e) => setError(String(e))); };
  useEffect(() => {
    if (section === "akun") muatAkun();
  }, [section, backend]);

  function keluarkan(email: string) {
    setConfirmLogout(null);
    backend.removeAccount(email)
      .then((next) => {
        if (email === backend.account) onAccount(next);
        else muatAkun();
      })
      .catch((e) => setError(String(e)));
  }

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

  useEffect(() => {
    // Backend tiruan pada test lama belum punya identities(); panggil dengan aman.
    const ambil = backend.identities;
    if (!ambil) return;
    ambil.call(backend).then((list) => {
      setIdentities(list);
      const first = list[0];
      if (!first) return;
      setIdentityId(first.id);
      setIdentityName(first.name);
      if (list.length > 1 && first.textSignature) setDraft(first.textSignature);
    }).catch(() => {});
  }, [backend]);

  useEffect(() => {
    // Backend tiruan pada test lama belum punya capabilities(); panggil dengan aman.
    const ambil = backend.capabilities;
    if (!ambil) return;
    ambil.call(backend).then(setCaps).catch(() => setCaps(null));
  }, [backend]);

  useEffect(() => {
    if (section !== "libur" || libur) return;
    backend.vacation()
      .then((v) => { setLibur(v); setLiburDraft(v); })
      .catch((e) => setLiburError(String(e)));
  }, [section, libur, backend]);

  useEffect(() => {
    // Aturan di server dimuat sekali saat tab dibuka, bersama folder dan label untuk editornya.
    if (section !== "aturan" || sieve) return;
    backend.sieveGet()
      .then((s) => { setSieve(s); setSieveRules(s.rules); setSieveDirty(false); setSieveError(""); })
      .catch((e) => setSieveError(String(e)));
    backend.snapshot({ mailbox: null }, 1).then((s) => setSieveFolders(s.folders)).catch(() => {});
    backend.labelList().then(setSieveLabels).catch(() => {});
  }, [section, sieve, backend]);

  useEffect(() => {
    if (section !== "penyimpanan" || quotas) return;
    backend.quota().then(setQuotas).catch((e) => setQuotaError(String(e)));
  }, [section, quotas, backend]);

  /** Tanggal dari layar (YYYY-MM-DD) menjadi UTC sesuai kontrak server. */
  function keUtc(tanggal: string, akhirHari: boolean): string | null {
    const bersih = tanggal.trim();
    if (!bersih) return null;
    return `${bersih}T${akhirHari ? "23:59:59" : "00:00:00"}Z`;
  }

  async function simpanLibur() {
    if (!liburDraft) return;
    setLiburBusy(true);
    setLiburError("");
    setLiburSaved(false);
    try {
      await backend.setVacation(liburDraft);
      setLibur(liburDraft);
      setLiburSaved(true);
    } catch (e) {
      setLiburError(String(e));
    } finally {
      setLiburBusy(false);
    }
  }

  async function save() {
    setError("");
    setSaved(false);
    try {
      if (identities.length > 1) {
        const updated = await backend.identityUpdate(identityId, identityName, draft);
        setDraft(updated.textSignature);
      } else {
        await backend.setSetting("signature", draft);
      }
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
            {SECTIONS.filter((s) => (s.id !== "libur" || caps?.vacation) && (s.id !== "aturan" || caps?.sieve)).map(({ id, label, icon: Icon }) => (
              <button key={id} role="tab" aria-selected={section === id} className={`nav-item ${section === id ? "active" : ""}`}
                onClick={() => { setSection(id); setError(""); setSaved(false); }}>
                <Icon size={17} /> <span>{label}</span>
              </button>
            ))}
          </div>
        </aside>

        <div className="dialog-main">
          <button className="icon-btn dialog-close" aria-label="Tutup" onClick={onClose}><IconX size={16} /></button>

          {section === "umum" && (
            <section role="tabpanel" aria-label="Umum">
              <h3>Umum</h3>
              {([
                ["theme", "Tema", [["system", "Ikuti sistem"], ["light", "Terang"], ["dark", "Gelap"]]],
                ["density", "Kepadatan", [["comfortable", "Nyaman"], ["compact", "Rapat"]]],
                ["syncMinutes", "Sinkronisasi", [["1", "Tiap 1 menit"], ["5", "Tiap 5 menit"], ["15", "Tiap 15 menit"], ["30", "Tiap 30 menit"], ["0", "Manual saja"]]],
              ] as [string, string, string[][]][]).map(([key, label, opsi]) => (
                <div className="setting-row" key={key}>
                  <label htmlFor={`umum-${key}`}>{label}</label>
                  <select id={`umum-${key}`} value={umum[key] ?? opsi[0][0]} onChange={async (e) => {
                    const value = e.target.value;
                    setUmum((old) => ({ ...old, [key]: value }));
                    setError(""); setSaved(false);
                    try {
                      await backend.setSetting(key, value);
                      if (key === "theme") (await import("./theme")).applyTheme(value);
                      if (key === "density") (await import("./theme")).applyDensity(value);
                      setSaved(true);
                    } catch (err) { setError(String(err)); }
                  }}>
                    {opsi.map(([v, t]) => <option key={v} value={v}>{t}</option>)}
                  </select>
                </div>
              ))}
              {([
                ["notifications", "Notifikasi email baru"],
                ["notifyInboxOnly", "Hanya Kotak Masuk"],
                ["hideOnClose", "Sembunyikan ke tray saat jendela ditutup"],
              ] as [string, string][]).map(([key, label]) => (
                <label className="cal-check" key={key}>
                  <input type="checkbox" checked={(umum[key] ?? "on") !== "off"} aria-label={label}
                    onChange={async (e) => {
                      const value = e.target.checked ? "on" : "off";
                      setUmum((old) => ({ ...old, [key]: value }));
                      try { await backend.setSetting(key, value); setSaved(true); } catch (err) { setError(String(err)); }
                    }} />
                  {label}
                </label>
              ))}
              <label className="cal-check">
                <input type="checkbox" checked={autostart} aria-label="Mulai saat login"
                  onChange={async (e) => {
                    setAutostart(e.target.checked);
                    try { await backend.autostartSet(e.target.checked); setSaved(true); } catch (err) { setError(String(err)); }
                  }} />
                Mulai saat login
              </label>
              <p className="note">Untuk menjadikan Lettra aplikasi email bawaan, atur di Pengaturan Sistem.</p>
              {error && <p className="error" role="alert">{error}</p>}
              {saved && <span className="note" role="status">Tersimpan</span>}
            </section>
          )}

          {section === "akun" && (
            <section role="tabpanel" aria-label="Akun">
              <h3>Akun</h3>
              <div className="account-list">
                {accountList.map((a) => (
                  <div key={a.email} className="account-list-row">
                    <div className="account-meta">
                      <b>{a.email}{a.current && <span className="tag-current">Aktif</span>}</b>
                      <small>{a.server}</small>
                    </div>
                    {confirmLogout === a.email ? (
                      <div className="confirm-row">
                        <p className="note">Keluar dari {a.email}? Cache email akun ini di komputer ini dihapus, termasuk email yang belum terkirim.</p>
                        <button className="btn-danger" onClick={() => keluarkan(a.email)}>Ya, keluar</button>
                        <button className="btn-line" onClick={() => setConfirmLogout(null)}>Batal</button>
                      </div>
                    ) : (
                      <button className="btn-line" aria-label={`Keluar dari ${a.email}`} onClick={() => setConfirmLogout(a.email)}>Keluar</button>
                    )}
                  </div>
                ))}
              </div>
              {accountList.length === 0 && <p className="note">Memuat akun…</p>}
            </section>
          )}

          {section === "tanda-tangan" && (
            <section role="tabpanel" aria-label="Tanda tangan">
              <h3>Tanda tangan</h3>
              {identities.length > 1 && (
                <div className="setting-row">
                  <label htmlFor="sig-identity">Identitas</label>
                  <select id="sig-identity" value={identityId} onChange={(e) => {
                    const next = identities.find((i) => i.id === e.target.value);
                    if (!next) return;
                    setIdentityId(next.id);
                    setIdentityName(next.name);
                    setDraft(next.textSignature);
                    setSaved(false);
                  }}>
                    {identities.map((i) => <option key={i.id} value={i.id}>{i.name} &lt;{i.email}&gt;</option>)}
                  </select>
                </div>
              )}
              {identities.length > 1 && (
                <div className="setting-row">
                  <label htmlFor="sig-name">Nama pengirim</label>
                  <input id="sig-name" value={identityName} onChange={(e) => { setIdentityName(e.target.value); setSaved(false); }} />
                </div>
              )}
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

          {section === "mengirim" && (
            <section role="tabpanel" aria-label="Mengirim">
              <h3>Mengirim</h3>
              <p className="note">Tunda kirim memberi waktu untuk membatalkan pengiriman. Pengaturan ini dipakai sebagai nilai awal di jendela tulis.</p>
              <div className="setting-row">
                <label htmlFor="hold-seconds">Tunda kirim bawaan</label>
                <select id="hold-seconds" value={hold} onChange={async (e) => {
                  const detik = Number(e.target.value);
                  setHold(detik);
                  setError("");
                  setSaved(false);
                  try { await backend.setSetting("holdSeconds", String(detik)); setSaved(true); } catch (err) { setError(String(err)); }
                }}>
                  <option value={0}>Langsung</option>
                  <option value={10}>10 detik</option>
                  <option value={20}>20 detik</option>
                  <option value={30}>30 detik</option>
                  <option value={60}>60 detik</option>
                </select>
              </div>
              {error && <p className="error" role="alert">{error}</p>}
              {saved && <span className="note" role="status">Tersimpan</span>}
            </section>
          )}

          {section === "aturan" && (
            <section role="tabpanel" aria-label="Aturan">
              <h3>Aturan email masuk</h3>
              {sieveError && !sieve && <p className="error" role="alert">{sieveError}</p>}
              {!sieve && !sieveError && <p className="note">Memuat…</p>}
              {sieve && !sieve.editable && (
                <>
                  <p className="note">Skrip ini dibuat di tempat lain dan tidak bisa disunting di sini.</p>
                  <pre className="source-text">{sieve.raw}</pre>
                  <button className="btn-line" onClick={async () => {
                    try {
                      await backend.sieveSave([], true);
                      setSieve({ rules: [], editable: true, otherActive: null, raw: null });
                      setSieveRules([]);
                      setSieveSaved(true);
                    } catch (e) { setSieveError(String(e)); }
                  }}>Ganti dengan aturan Lettra</button>
                </>
              )}
              {sieve?.editable && (
                <>
                  {sieveRules.length === 0 && <p className="note">Belum ada aturan.</p>}
                  {sieveRules.map((rule, index) => (
                    <div key={rule.id} className="rule-list-item">
                      <label className="cal-check">
                        <input type="checkbox" checked={rule.enabled} aria-label={`Aktifkan ${rule.name}`}
                          onChange={(e) => {
                            setSieveRules((old) => old.map((r, i) => (i === index ? { ...r, enabled: e.target.checked } : r)));
                            setSieveDirty(true); setSieveSaved(false);
                          }} />
                      </label>
                      <div className="rule-list-text">
                        <b>{rule.name}</b>
                        <small>{rule.conditions.length} syarat · {rule.actions.length} tindakan</small>
                      </div>
                      <button className="icon-btn" aria-label={`Naikkan ${rule.name}`} disabled={index === 0}
                        onClick={() => {
                          setSieveRules((old) => {
                            const next = [...old];
                            [next[index - 1], next[index]] = [next[index], next[index - 1]];
                            return next;
                          });
                          setSieveDirty(true);
                        }}>↑</button>
                      <button className="icon-btn" aria-label={`Turunkan ${rule.name}`} disabled={index === sieveRules.length - 1}
                        onClick={() => {
                          setSieveRules((old) => {
                            const next = [...old];
                            [next[index + 1], next[index]] = [next[index], next[index + 1]];
                            return next;
                          });
                          setSieveDirty(true);
                        }}>↓</button>
                      <button className="link" onClick={() => setEditing(rule)}>Ubah</button>
                      <button className="link danger" onClick={() => {
                        setSieveRules((old) => old.filter((_, i) => i !== index));
                        setSieveDirty(true); setSieveSaved(false);
                      }}>Hapus</button>
                    </div>
                  ))}
                  <div className="row">
                    <button className="btn-line inline" onClick={() => setEditing({
                      id: `r${sieveRules.length + 1}`, name: "", enabled: true, matchAll: true, conditions: [], actions: [], stop: false,
                    })}>Tambah aturan</button>
                    <button className="btn-dark inline" disabled={!sieveDirty} onClick={async () => {
                      setSieveError("");
                      try {
                        await backend.sieveSave(sieveRules, false);
                        setSieveDirty(false); setSieveSaved(true); setAskReplace(null);
                      } catch (e) {
                        const pesan = String(e);
                        if (pesan.startsWith("OTHER_ACTIVE:")) { setAskReplace(pesan.slice(13)); return; }
                        setSieveError(pesan);
                      }
                    }}>Simpan</button>
                    {sieveSaved && <span className="note" role="status">Tersimpan</span>}
                  </div>
                  {askReplace && (
                    <div className="confirm-row">
                      <p className="note">Skrip lain yang aktif ({askReplace}) akan dinonaktifkan.</p>
                      <button className="btn-danger" onClick={async () => {
                        try {
                          await backend.sieveSave(sieveRules, true);
                          setSieveDirty(false); setSieveSaved(true); setAskReplace(null);
                        } catch (e) { setSieveError(String(e)); }
                      }}>Lanjutkan</button>
                      <button className="btn-line" onClick={() => setAskReplace(null)}>Batal</button>
                    </div>
                  )}
                  {sieve.otherActive && !askReplace && (
                    <p className="note">Skrip lain yang aktif: {sieve.otherActive}</p>
                  )}
                  {sieveError && <p className="error" role="alert">{sieveError}</p>}
                </>
              )}
              {editing && (
                <RuleEditor rule={editing} folders={sieveFolders} labels={sieveLabels}
                  onSave={(rule) => {
                    setSieveRules((old) => (old.some((r) => r.id === rule.id) ? old.map((r) => (r.id === rule.id ? rule : r)) : [...old, rule]));
                    setSieveDirty(true); setSieveSaved(false); setEditing(null);
                  }}
                  onClose={() => setEditing(null)} />
              )}
            </section>
          )}

          {section === "penyimpanan" && (
            <section role="tabpanel" aria-label="Penyimpanan">
              <h3>Penyimpanan</h3>
              {quotaError && <p className="error" role="alert">{quotaError}</p>}
              {!quotas && !quotaError && <p className="note">Memuat…</p>}
              {quotas && quotas.length === 0 && <p className="note">Server tidak membatasi penyimpanan.</p>}
              {quotas?.map((q) => {
                const persen = q.limit ? Math.min(100, Math.round((q.used / q.limit) * 100)) : 0;
                const warna = persen >= 95 ? "danger" : persen >= 80 ? "warn" : "ok";
                return (
                  <div key={q.name} className="quota">
                    <div className="quota-head"><b>{q.name}</b><span>{q.limit ? `${formatBytes(q.used)} dari ${formatBytes(q.limit)}` : formatBytes(q.used)}</span></div>
                    {q.limit && <div className={`quota-bar ${warna}`}><span style={{ width: `${persen}%` }} /></div>}
                  </div>
                );
              })}
            </section>
          )}

          {section === "privasi" && (
            <section role="tabpanel" aria-label="Privasi">
              <h3>Privasi</h3>
              <p className="note">Gambar dari pengirim ini ditampilkan otomatis.</p>
              {trusted.length === 0 && <p className="note">Belum ada pengirim tepercaya.</p>}
              {trusted.map((alamat) => (
                <div key={alamat} className="contact-item">
                  <span>{alamat}</span>
                  <button className="link" onClick={() => {
                    backend.trustSender(alamat, false).then(setTrusted).catch((e) => setError(String(e)));
                  }}>Hapus</button>
                </div>
              ))}
              {error && <p className="error" role="alert">{error}</p>}
            </section>
          )}

          {section === "libur" && (
            <section role="tabpanel" aria-label="Balasan otomatis">
              <h3>Balasan otomatis</h3>
              <p className="note">Dikirim ke orang yang mengirim email selama tanggal yang dipilih.</p>
              {!liburDraft && !liburError && <p className="note">Memuat…</p>}
              {liburError && !liburDraft && <p className="error" role="alert">{liburError}</p>}
              {liburDraft && (
                <>
                  <label className="cal-check">
                    <input type="checkbox" checked={liburDraft.enabled} aria-label="Aktifkan balasan otomatis"
                      onChange={(e) => { setLiburDraft({ ...liburDraft, enabled: e.target.checked }); setLiburSaved(false); }} />
                    Aktifkan
                  </label>
                  <div className="setting-row">
                    <label htmlFor="libur-subject">Subjek</label>
                    <input id="libur-subject" value={liburDraft.subject} maxLength={200}
                      onChange={(e) => { setLiburDraft({ ...liburDraft, subject: e.target.value }); setLiburSaved(false); }} />
                  </div>
                  <div className="setting-row stack">
                    <label htmlFor="libur-body">Isi pesan</label>
                    <textarea id="libur-body" rows={5} maxLength={5000} value={liburDraft.textBody}
                      onChange={(e) => { setLiburDraft({ ...liburDraft, textBody: e.target.value }); setLiburSaved(false); }} />
                  </div>
                  <p className="note">{liburDraft.textBody.length}/5000 karakter</p>
                  <div className="cal-row">
                    <div className="setting-row">
                      <label htmlFor="libur-from">Mulai</label>
                      <input id="libur-from" type="date" value={(liburDraft.fromDate ?? "").slice(0, 10)}
                        onChange={(e) => { setLiburDraft({ ...liburDraft, fromDate: keUtc(e.target.value, false) }); setLiburSaved(false); }} />
                    </div>
                    <div className="setting-row">
                      <label htmlFor="libur-to">Selesai</label>
                      <input id="libur-to" type="date" value={(liburDraft.toDate ?? "").slice(0, 10)}
                        onChange={(e) => { setLiburDraft({ ...liburDraft, toDate: keUtc(e.target.value, true) }); setLiburSaved(false); }} />
                    </div>
                  </div>
                  {liburError && <p className="error" role="alert">{liburError}</p>}
                  <div className="row">
                    <button className="btn-dark inline" disabled={liburBusy} onClick={() => void simpanLibur()}>Simpan</button>
                    {liburSaved && <span className="note" role="status">Tersimpan</span>}
                  </div>
                </>
              )}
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
