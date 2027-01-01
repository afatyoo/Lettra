import { useEffect, useRef, useState } from "react";
import { IconBell, IconDatabase, IconFileImport, IconFilter, IconInfoCircle, IconLock, IconPencil, IconPlane, IconPlus, IconTrash, IconSend, IconSettings, IconShieldLock, IconTemplate, IconUser, IconX } from "@tabler/icons-react";
import type { AccountInfo, AccountSummary, Backend, Capabilities, Folder, Identity, LabelDef, QuotaInfo, Rule, SieveState, Vacation } from "../data/backend";
import { PstImport } from "./PstImport";
import { DEFAULT_HOLD } from "./Composer";
import { RuleEditor } from "./RuleEditor";
import { formatBytes } from "./format";
import { newSignatureId, parseLibrary, SIGNATURES_KEY, signatureFor, signatureText, type SignatureLibrary, type SignatureUse } from "./signatures";
import { dayToUtc, utcToDay } from "./schedule";
import { EDGES, useMovableDialog } from "./movableDialog";
import { SignatureEditor } from "./SignatureEditor";
import { TemplateSettings } from "./TemplateSettings";
import { checkForUpdate, followsBeta, inDesktopApp, setFollowsBeta, updatesFromRepo, type AvailableUpdate } from "../updater";
import { getLang, setLang, t, useLang, type Lang } from "../i18n";

import { KeySettings } from "./KeySettings";
import { DavSettings } from "./DavSettings";
import { NotificationStatus } from "./NotificationStatus";

export type SettingsSection = Section;
type Section = "aturan" | "impor" | "penyimpanan" | "umum" | "akun" | "tanda-tangan" | "template" | "mengirim" | "libur" | "privasi" | "enkripsi" | "notifikasi" | "tentang";

const SECTIONS: { id: Section; label: string; icon: typeof IconUser }[] = [
  { id: "umum", label: "Umum", icon: IconSettings },
  { id: "akun", label: "Akun", icon: IconUser },
  { id: "tanda-tangan", label: "Tanda tangan", icon: IconPencil },
  { id: "template", label: "Template", icon: IconTemplate },
  { id: "mengirim", label: "Mengirim", icon: IconSend },
  { id: "aturan", label: "Aturan", icon: IconFilter },
  { id: "penyimpanan", label: "Penyimpanan", icon: IconDatabase },
  { id: "impor", label: "Impor", icon: IconFileImport },
  { id: "privasi", label: "Privasi", icon: IconShieldLock },
  { id: "enkripsi", label: "Enkripsi", icon: IconLock },
  { id: "libur", label: "Balasan otomatis", icon: IconPlane },
  { id: "notifikasi", label: "Notifikasi", icon: IconBell },
  { id: "tentang", label: "Tentang", icon: IconInfoCircle },
];

/** Bagian Pengaturan yang berlaku untuk akun ini. */
export const visibleSections = (caps: Capabilities | null) =>
  SECTIONS.filter((s) => (s.id !== "libur" || caps?.vacation) && (s.id !== "aturan" || caps) && (s.id !== "penyimpanan" || caps?.quota !== false));

const REPO = "https://github.com/afatyoo/Lettra";
const SIGNATURE_MAX = 500;
/** Batas tanda tangan teks di identitas server (identity.rs). */
const IDENTITY_SIGNATURE_MAX = 1000;
/** Dihitung per karakter Unicode, sama dengan Rust. */
const firstChars = (text: string, max: number) => [...text].slice(0, max).join("");

export function SettingsDialog({ backend, signature, initialSection = "umum", onSignatureSaved, onAccount, onClose }: {
  backend: Backend;
  signature: string;
  initialSection?: Section;
  onSignatureSaved: (value: string) => void;
  /** Dipanggil setelah akun yang sedang dipilih keluar: akun berikutnya, atau null. */
  onAccount: (next: AccountInfo | null) => void;
  onClose: () => void;
}) {
  useLang();
  const [section, setSection] = useState<Section>(initialSection);
  const [accountList, setAccountList] = useState<AccountSummary[]>([]);
  const [draft, setDraft] = useState(signature);
  /** null = tanda tangan teks biasa; string = HTML dari editor berformat. */
  const [draftHtml, setDraftHtml] = useState<string | null>(null);
  const [fromRepo, setFromRepo] = useState(false);
  const [beta, setBeta] = useState(followsBeta);
  useEffect(() => { void updatesFromRepo().then(setFromRepo); }, []);
  const [upd, setUpd] = useState<{ state: "idle" | "checking" | "none" | "available" | "installing" | "error"; update?: AvailableUpdate; progress?: number | null; message?: string }>({ state: "idle" });
  function checkNow() {
    setUpd({ state: "checking" });
    checkForUpdate()
      .then((u) => setUpd(u ? { state: "available", update: u } : { state: "none" }))
      .catch((e) => setUpd({ state: "error", message: String(e) }));
  }
  const [lib, setLib] = useState<SignatureLibrary>(() => parseLibrary({ signature }, t("Tanda tangan")));
  const [sigId, setSigId] = useState<string | null>(() => parseLibrary({ signature }, t("Tanda tangan")).list[0]?.id ?? null);
  const [sigName, setSigName] = useState(() => parseLibrary({ signature }, t("Tanda tangan")).list[0]?.name ?? "");
  const [error, setError] = useState("");
  const [saved, setSaved] = useState(false);
  const [confirmLogout, setConfirmLogout] = useState<string | null>(null);
  const [unsent, setUnsent] = useState<{ total: number; scheduled: number } | null>(null);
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
  const [hold, setHold] = useState(DEFAULT_HOLD);
  const [trusted, setTrusted] = useState<string[]>([]);
  const [umum, setUmum] = useState<Record<string, string | undefined>>({});
  /** null: status di sistem belum terbaca. */
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [sieve, setSieve] = useState<SieveState | null>(null);
  const [sieveRules, setSieveRules] = useState<Rule[]>([]);
  const [sieveFolders, setSieveFolders] = useState<Folder[]>([]);
  const [sieveLabels, setSieveLabels] = useState<LabelDef[]>([]);
  const rulesNow = useRef(sieveRules);
  rulesNow.current = sieveRules;
  /** Aturan yang diubah selagi penyimpanan berjalan tetap dianggap belum disimpan. */
  const sieveDone = () => { const same = rulesNow.current === sieveRules; setSieveDirty(!same); setSieveSaved(same); setAskReplace(null); };
  const [sieveDirty, setSieveDirty] = useState(false);
  const [sieveError, setSieveError] = useState("");
  const [sieveSaved, setSieveSaved] = useState(false);
  const [editing, setEditing] = useState<Rule | null>(null);
  const [askReplace, setAskReplace] = useState<string | null>(null);
  const [askForeign, setAskForeign] = useState(false);
  /** Dibaca penangan tombol, yang dipasang sekali saja. */
  const editingRule = useRef(false);
  editingRule.current = !!editing;
  /** Template tetap terpasang setelah dibuka, supaya tulisan yang belum disimpan tidak hilang saat pindah bagian. */
  const templatesOpened = useRef(false);
  if (section === "template") templatesOpened.current = true;
  const [quotas, setQuotas] = useState<QuotaInfo[] | null>(null);
  const [quotaError, setQuotaError] = useState("");
  const dialog = useRef<HTMLDivElement>(null);
  const movable = useMovableDialog("lettra.settingsBox");
  // Tarikan yang mulai di dalam dialog lalu dilepas di luar tidak boleh menutupnya.
  const pressedInside = useRef(false);
  // Di jendela pendek, bagian yang sedang dibuka bisa berada di luar daftar yang terlihat.
  useEffect(() => { dialog.current?.querySelector(".dialog-nav [aria-selected=true]")?.scrollIntoView?.({ block: "nearest" }); }, [section]);

  const muatAkun = () => { backend.accounts().then(setAccountList).catch((e) => setError(String(e))); };
  useEffect(() => {
    if (section === "akun") muatAkun();
  }, [section, backend]);

  function tanyaKeluar(email: string) {
    setUnsent(null);
    setConfirmLogout(email);
    backend.unsent?.(email).then((n) => setUnsent(n.total > 0 ? n : null)).catch(() => {});
  }

  function keluarkan(email: string) {
    setConfirmLogout(null);
    backend.removeAccount(email)
      .then((next) => {
        if (email === backend.account) onAccount(next);
        else muatAkun();
      })
      .catch((e) => setError(String(e)));
  }

  useEffect(() => { dialog.current?.focus(); }, []);
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      // Editor aturan masih terbuka: Esc tidak boleh membuang aturan yang belum disimpan.
      if (e.key === "Escape" && !editingRule.current) onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    // Pilihan yang sudah diklik pengguna tidak ditimpa jawaban yang datang belakangan.
    backend.autostartGet?.().then((on) => setAutostart((old) => old ?? on)).catch(() => {});
  }, [backend]);

  useEffect(() => {
    if (section === "tentang" && !version) backend.version().then(setVersion).catch(() => setVersion(t("tidak diketahui")));
  }, [section, version, backend]);

  useEffect(() => {
    // Kumpulan tanda tangan; backend tiruan lama mungkin belum punya settings().
    const ambil = backend.settings;
    if (!ambil) return;
    ambil.call(backend).then((s) => {
      // Pilihan yang sudah diklik pengguna tidak ditimpa jawaban yang datang belakangan.
      setUmum((old) => ({ ...s, ...old }));
      if (s?.holdSeconds) setHold(Number(s.holdSeconds));
      if (!s || !s[SIGNATURES_KEY]) return;
      const next = parseLibrary(s, t("Tanda tangan"));
      setLib(next);
      const first = next.list[0];
      setSigId(first?.id ?? null); setSigName(first?.name ?? ""); setDraft(first?.text ?? ""); setDraftHtml(first?.html ?? null);
    }).catch(() => {});
  }, [backend]);

  /** Kumpulan dengan isi editor yang sedang dibuka ikut dimasukkan. */
  function libWithDraft(): SignatureLibrary {
    if (!sigId) return lib;
    return { ...lib, list: lib.list.map((x) => {
      if (x.id !== sigId) return x;
      const { html: _lama, ...rest } = x;
      return { ...rest, name: sigName.trim() || x.name, text: draft, ...(draftHtml !== null ? { html: draftHtml } : {}) };
    }) };
  }
  function pilihSig(id: string, from: SignatureLibrary) {
    const x = from.list.find((y) => y.id === id);
    setSigId(x?.id ?? null); setSigName(x?.name ?? ""); setDraft(x?.text ?? ""); setDraftHtml(x?.html ?? null); setSaved(false);
  }
  function sigBaru() {
    const cur = libWithDraft();
    const x = { id: newSignatureId(), name: t("Tanda tangan {n}", { n: cur.list.length + 1 }), text: "" };
    const next = { ...cur, list: [...cur.list, x], newId: cur.newId ?? x.id, replyId: cur.replyId ?? x.id };
    setLib(next); pilihSig(x.id, next);
  }
  function sigHapus() {
    if (!sigId) return;
    const list = lib.list.filter((x) => x.id !== sigId);
    const keep = (id: string | null) => (id === sigId ? null : id);
    const byIdentity = Object.fromEntries(Object.entries(lib.byIdentity ?? {}).map(([key, use]) => [key, { newId: keep(use.newId), replyId: keep(use.replyId) }]));
    const next = { ...lib, list, newId: keep(lib.newId), replyId: keep(lib.replyId), ...(lib.byIdentity ? { byIdentity } : {}) };
    setLib(next);
    if (list[0]) pilihSig(list[0].id, next); else { setSigId(null); setSigName(""); setDraft(""); setDraftHtml(null); }
  }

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
      // Akun yang dulu menyimpan tanda tangan di identitas server: jadikan isi awal kumpulan.
      if (list.length > 1 && first.textSignature) {
        setLib((cur) => {
          if (cur.list.length) return cur;
          const x = { id: "default", name: t("Tanda tangan"), text: first.textSignature };
          setSigId(x.id); setSigName(x.name); setDraft(x.text);
          return { list: [x], newId: x.id, replyId: x.id };
        });
      }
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
      .then((v) => {
        // Versi lama menyimpan harinya dalam UTC. Harinya tetap, batasnya jadi waktu setempat saat disimpan.
        const next = {
          ...v,
          fromDate: v.fromDate?.endsWith("T00:00:00Z") ? dayToUtc(utcToDay(v.fromDate, false), false) : v.fromDate,
          toDate: v.toDate?.endsWith("T23:59:59Z") ? dayToUtc(utcToDay(v.toDate, true), true) : v.toDate,
        };
        setLibur(next); setLiburDraft(next); setLiburError("");
      })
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
    backend.quota().then((q) => { setQuotas(q); setQuotaError(""); }).catch((e) => setQuotaError(String(e)));
  }, [section, quotas, backend]);

  useEffect(() => {
    if (section === "privasi") backend.trustedSenders().then(setTrusted).catch((e) => setError(String(e)));
  }, [section, backend]);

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
      let next = libWithDraft();
      if (next.list.length === 0 && draft.trim()) {
        const x = { id: "default", name: sigName.trim() || t("Tanda tangan"), text: draft };
        next = { list: [x], newId: x.id, replyId: x.id };
        setSigId(x.id);
      }
      setLib(next);
      await backend.setSetting(SIGNATURES_KEY, next.list.length ? JSON.stringify(next) : "");
      const utama = signatureText(next, "new");
      // Salinan untuk versi lama dibatasi Rust; yang lengkap sudah tersimpan di kumpulan.
      await backend.setSetting("signature", firstChars(utama, SIGNATURE_MAX));
      const identity = identities.find((i) => i.id === identityId);
      if (identity && (identities.length > 1 || identityName.trim() !== identity.name.trim())) {
        const textSignature = identities.length > 1 ? firstChars(signatureFor(next, "new", identityId)?.text ?? "", IDENTITY_SIGNATURE_MAX) : identity.textSignature;
        await backend.identityUpdate(identityId, identityName, textSignature);
        setIdentities((old) => old.map((i) => (i.id === identityId ? { ...i, name: identityName.trim(), textSignature } : i)));
      }
      onSignatureSaved(utama);
      setSaved(true);
    } catch (e) {
      setError(String(e));
    }
  }

  const htmlEscape = (v: string) => v.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const editor = draftHtml !== null ? (
    <>
              <div className="setting-row">
                <label htmlFor="sig-format">{t("Format")}</label>
                <select id="sig-format" value="html" onChange={() => { setDraftHtml(null); setSaved(false); }}>
                  <option value="text">{t("Teks biasa")}</option>
                  <option value="html">{t("Berformat (HTML)")}</option>
                </select>
              </div>
              <SignatureEditor value={draftHtml} onChange={(html, text) => { setDraftHtml(html); setDraft(text); setSaved(false); }} />
              <p className="note">{t("Logo diperkecil otomatis. Gambar ikut terkirim di dalam email.")}</p>
    </>
  ) : (
    <>
              {sigId && (
                <div className="setting-row">
                  <label htmlFor="sig-format">{t("Format")}</label>
                  <select id="sig-format" value="text" onChange={() => { setDraftHtml(htmlEscape(draft).replace(/\n/g, "<br>")); setSaved(false); }}>
                    <option value="text">{t("Teks biasa")}</option>
                    <option value="html">{t("Berformat (HTML)")}</option>
                  </select>
                </div>
              )}
              <p className="note">{t("Ditempel otomatis di email baru, balasan, dan teruskan.")}</p>
              <textarea value={draft} maxLength={SIGNATURE_MAX} rows={6} aria-label={t("Isi tanda tangan")}
                placeholder={t("Nama lengkap\nJabatan · Kantor")} onChange={(e) => { setDraft(e.target.value); setSaved(false); }} />
              <p className="note">{draft.length}/{SIGNATURE_MAX} {" "}{t("karakter")}</p>
    </>
  );

  return (
    <div className="overlay" data-testid="settings-overlay" onPointerDown={(e) => { pressedInside.current = e.target !== e.currentTarget; }}
      onClick={() => { if (!pressedInside.current) onClose(); pressedInside.current = false; }}>
      <div ref={dialog} className="dialog" role="dialog" aria-modal="true" aria-label={t("Pengaturan")} tabIndex={-1}
        style={movable.style} onPointerDown={movable.onPointerDown} onDoubleClick={movable.onDoubleClick}
        onClick={(e) => { e.stopPropagation(); pressedInside.current = false; }}>
        {EDGES.map((edge) => <div key={edge} className={`dialog-edge ${edge}`} aria-hidden="true" onPointerDown={(e) => { e.stopPropagation(); pressedInside.current = true; movable.startResize(e, edge); }} />)}
        <aside className="dialog-nav">
          <h2>{t("Pengaturan")}</h2>
          <div role="tablist" aria-orientation="vertical">
            {visibleSections(caps).map(({ id, label, icon: Icon }) => (
              <button key={id} role="tab" aria-selected={section === id} className={`nav-item ${section === id ? "active" : ""}`}
                onClick={() => { setSection(id); setError(""); setSaved(false); }}>
                <Icon size={17} /> <span>{t(label)}</span>
              </button>
            ))}
          </div>
        </aside>

        <div className="dialog-main">
          <button className="icon-btn dialog-close" aria-label={t("Tutup")} onClick={onClose}><IconX size={16} /></button>

          {section === "umum" && (
            <section role="tabpanel" aria-label={t("Umum")}>
              <h3>{t("Umum")}</h3>
              <div className="setting-row">
                <label htmlFor="umum-lang">{t("Bahasa")}</label>
                <select id="umum-lang" value={getLang()} onChange={(e) => setLang(e.target.value as Lang)}>
                  <option value="id">Bahasa Indonesia</option>
                  <option value="en">English</option>
                </select>
              </div>
              {([
                ["theme", t("Tema"), [["system", t("Ikuti sistem")], ["light", t("Terang")], ["dark", t("Gelap")]]],
                ["density", t("Kepadatan"), [["comfortable", t("Nyaman")], ["compact", t("Rapat")]]],
                ["syncMinutes", t("Sinkronisasi"), [["1", t("Tiap 1 menit")], ["5", t("Tiap 5 menit")], ["15", t("Tiap 15 menit")], ["30", t("Tiap 30 menit")], ["0", t("Manual saja")]]],
              ] as [string, string, string[][]][]).map(([key, label, opsi]) => (
                <div className="setting-row" key={key}>
                  <label htmlFor={`umum-${key}`}>{label}</label>
                  <select id={`umum-${key}`} value={umum[key] ?? (key === "syncMinutes" ? "5" : opsi[0][0])} onChange={async (e) => {
                    const value = e.target.value, before = umum[key];
                    setUmum((old) => ({ ...old, [key]: value }));
                    setError(""); setSaved(false);
                    try {
                      await backend.setSetting(key, value);
                      if (key === "theme") (await import("./theme")).applyTheme(value);
                      if (key === "density") (await import("./theme")).applyDensity(value);
                      setSaved(true);
                    } catch (err) { setUmum((old) => ({ ...old, [key]: before })); setError(String(err)); }
                  }}>
                    {opsi.map(([v, text]) => <option key={v} value={v}>{text}</option>)}
                  </select>
                </div>
              ))}
              {([
                ["notifications", t("Notifikasi email baru")],
                ["notifyInboxOnly", t("Hanya Kotak Masuk")],
                ["hideOnClose", t("Sembunyikan ke tray saat jendela ditutup")],
              ] as [string, string][]).map(([key, label]) => (
                <label className="cal-check" key={key}>
                  <input type="checkbox" checked={(umum[key] ?? (key === "hideOnClose" ? "off" : "on")) !== "off"} aria-label={label}
                    onChange={async (e) => {
                      const value = e.target.checked ? "on" : "off", before = umum[key];
                      setUmum((old) => ({ ...old, [key]: value }));
                      setError(""); setSaved(false);
                      try { await backend.setSetting(key, value); setSaved(true); } catch (err) { setUmum((old) => ({ ...old, [key]: before })); setError(String(err)); }
                    }} />
                  {label}
                </label>
              ))}
              <label className="cal-check">
                <input type="checkbox" checked={autostart ?? false} aria-label={t("Mulai saat login")}
                  onChange={async (e) => {
                    const on = e.target.checked;
                    setAutostart(on);
                    try { await backend.autostartSet(on); setSaved(true); } catch (err) { setAutostart(!on); setError(String(err)); }
                  }} />
                
                {t("Mulai saat login")}
              </label>
              <p className="note">{t("Untuk menjadikan Lettra aplikasi email bawaan, atur di Pengaturan Sistem.")}</p>
              {error && <p className="error" role="alert">{error}</p>}
              {saved && <span className="note" role="status">{t("Tersimpan")}</span>}
            </section>
          )}

          {section === "akun" && (
            <section role="tabpanel" aria-label={t("Akun")}>
              <h3>{t("Akun")}</h3>
              <div className="account-list">
                {accountList.map((a) => (
                  <div key={a.email} className="account-list-row">
                    <div className="account-meta">
                      <b>{a.email}{a.current && <span className="tag-current">{t("Aktif")}</span>}</b>
                      <small>{a.server}</small>
                    </div>
                    {confirmLogout === a.email ? (
                      <div className="confirm-row">
                        <p className="note">{t("Keluar dari")}{" "}{a.email}{t("? Cache email akun ini di komputer ini dihapus, termasuk email yang belum terkirim.")}</p>
                        {unsent && (
                          <p className="error" role="alert">
                            {t("{n} email di Kotak Keluar belum terkirim dan akan hilang.", { n: unsent.total })}
                            {unsent.scheduled > 0 && <>{" "}{t("{n} di antaranya terjadwal dan tidak akan terkirim.", { n: unsent.scheduled })}</>}
                          </p>
                        )}
                        <button className="btn-danger" onClick={() => keluarkan(a.email)}>{t("Ya, keluar")}</button>
                        <button className="btn-line" onClick={() => setConfirmLogout(null)}>{t("Batal")}</button>
                      </div>
                    ) : (
                      <button className="btn-line" aria-label={t("Keluar dari {email}", { email: a.email })} onClick={() => tanyaKeluar(a.email)}>{t("Keluar")}</button>
                    )}
                  </div>
                ))}
              </div>
              {accountList.length === 0 && <p className="note">{t("Memuat akun…")}</p>}
              {accountList.filter((a) => a.current).map((a) => <DavSettings key={a.email} backend={backend} account={a.email} />)}
            </section>
          )}

          {section === "tanda-tangan" && (
            <section role="tabpanel" aria-label={t("Tanda tangan")}>
              <h3>{t("Tanda tangan")}</h3>
              {identities.length > 1 && (
                <div className="setting-row">
                  <label htmlFor="sig-identity">{t("Identitas")}</label>
                  <select id="sig-identity" value={identityId} onChange={(e) => {
                    const next = identities.find((i) => i.id === e.target.value);
                    if (!next) return;
                    setIdentityId(next.id);
                    setIdentityName(next.name);
                    setSaved(false);
                  }}>
                    {identities.map((i) => <option key={i.id} value={i.id}>{i.name} &lt;{i.email}&gt;</option>)}
                  </select>
                </div>
              )}
              {identities.length > 0 && (
                <div className="setting-row">
                  <label htmlFor="sig-name">{t("Nama pengirim")}</label>
                  <input id="sig-name" value={identityName} onChange={(e) => { setIdentityName(e.target.value); setSaved(false); }} />
                </div>
              )}
              {(
                <div className="sig-lib">
                  <div className="sig-list" role="listbox" aria-label={t("Daftar tanda tangan")}>
                    {libWithDraft().list.map((x) => (
                      <button key={x.id} role="option" aria-selected={x.id === sigId} className={x.id === sigId ? "on" : ""}
                        onClick={() => { const cur = libWithDraft(); setLib(cur); pilihSig(x.id, cur); }}>{x.id === sigId ? (sigName || x.name) : x.name}</button>
                    ))}
                    {lib.list.length === 0 && <p className="note">{t("Belum ada tanda tangan.")}</p>}
                    <div className="sig-list-foot">
                      <button className="btn-line inline" onClick={sigBaru}><IconPlus size={14} /> {t("Baru")}</button>
                      <button className="btn-line inline" disabled={!sigId} onClick={sigHapus}><IconTrash size={14} /> {t("Hapus")}</button>
                    </div>
                  </div>
                  <div className="sig-edit">
                    {sigId && (
                      <div className="setting-row">
                        <label htmlFor="sig-title">{t("Nama")}</label>
                        <input id="sig-title" type="text" value={sigName} onChange={(e) => { setSigName(e.target.value); setSaved(false); }} />
                      </div>
                    )}
                    {editor}
                  </div>
                </div>
              )}
              {lib.list.length > 0 && (
                <div className="sig-usage">
                  <h4 className="setting-sub">{t("Pemakaian")}</h4>
                  <div className="sig-use-grid" style={{ gridTemplateColumns: identities.length > 1 ? "minmax(0,1.3fr) 1fr 1fr" : "1fr 1fr" }}>
                    {identities.length > 1 && <span className="sig-use-head">{t("Identitas")}</span>}
                    <span className="sig-use-head">{t("Email baru")}</span>
                    <span className="sig-use-head">{t("Balas dan teruskan")}</span>
                    {(identities.length > 1 ? identities.map((i) => ({ id: i.id, label: `${i.name || i.email}` })) : [{ id: "", label: "" }]).map((row, index) => {
                      const umum = index === 0 || !row.id;
                      const use: SignatureUse = umum ? lib : (lib.byIdentity?.[row.id] ?? lib);
                      const ubah = (k: "newId" | "replyId", v: string | null) => {
                        const cur = libWithDraft();
                        if (umum) { setLib({ ...cur, [k]: v }); }
                        else {
                          const lama = cur.byIdentity?.[row.id] ?? { newId: cur.newId, replyId: cur.replyId };
                          setLib({ ...cur, byIdentity: { ...cur.byIdentity, [row.id]: { ...lama, [k]: v } } });
                        }
                        setSaved(false);
                      };
                      return (
                        <div key={row.id || "umum"} className="sig-use-row">
                          {identities.length > 1 && <span className="sig-use-name" title={row.label}>{row.label}{umum && <small> {t("(utama)")}</small>}</span>}
                          {(["newId", "replyId"] as const).map((k) => (
                            <select key={k} aria-label={`${k === "newId" ? t("Email baru") : t("Balas dan teruskan")}${row.label ? ` · ${row.label}` : ""}`}
                              id={umum ? `sig-${k}` : undefined}
                              value={use[k] ?? ""} onChange={(e) => ubah(k, e.target.value || null)}>
                              <option value="">{t("Tanpa tanda tangan")}</option>
                              {libWithDraft().list.map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
                            </select>
                          ))}
                        </div>
                      );
                    })}
                  </div>
                </div>
              )}
              {error && <p className="error" role="alert">{error}</p>}
              <div className="row">
                <button className="btn-dark inline" onClick={save}>{t("Simpan")}</button>
                <button className="btn-line inline" onClick={() => { setDraft(""); setDraftHtml((h) => (h !== null ? "" : null)); setSaved(false); }}>{t("Kosongkan")}</button>
                {saved && <span className="note" role="status">{t("Tersimpan")}</span>}
              </div>
            </section>
          )}

          {templatesOpened.current && <div hidden={section !== "template"}><TemplateSettings backend={backend} /></div>}

          {section === "mengirim" && (
            <section role="tabpanel" aria-label={t("Mengirim")}>
              <h3>{t("Mengirim")}</h3>
              <p className="note">{t("Tunda kirim memberi waktu untuk membatalkan pengiriman. Pengaturan ini dipakai sebagai nilai awal di jendela tulis.")}</p>
              <div className="setting-row">
                <label htmlFor="hold-seconds">{t("Tunda kirim bawaan")}</label>
                <select id="hold-seconds" value={hold} onChange={async (e) => {
                  const detik = Number(e.target.value);
                  setHold(detik);
                  setError("");
                  setSaved(false);
                  try { await backend.setSetting("holdSeconds", String(detik)); setSaved(true); } catch (err) { setHold(hold); setError(String(err)); }
                }}>
                  <option value={0}>{t("Langsung")}</option>
                  <option value={10}>{t("10 detik")}</option>
                  <option value={20}>{t("20 detik")}</option>
                  <option value={30}>{t("30 detik")}</option>
                  <option value={60}>{t("60 detik")}</option>
                </select>
              </div>
              {error && <p className="error" role="alert">{error}</p>}
              {saved && <span className="note" role="status">{t("Tersimpan")}</span>}
            </section>
          )}

          {section === "aturan" && (
            <section role="tabpanel" aria-label={t("Aturan")}>
              <h3>{t("Aturan email masuk")}</h3>
              {sieveError && !sieve && <p className="error" role="alert">{sieveError}</p>}
              {!sieve && !sieveError && <p className="note">{t("Memuat…")}</p>}
              {sieve && !sieve.editable && (
                <>
                  <p className="note">{t("Skrip ini dibuat di tempat lain dan tidak bisa disunting di sini.")}</p>
                  <pre className="source-text">{sieve.raw}</pre>
                  {!askForeign ? <button className="btn-line" onClick={() => setAskForeign(true)}>{t("Ganti dengan aturan Lettra")}</button> : <div className="confirm-row">
                  <p className="note">{t("Skrip di atas berhenti dipakai dan diganti aturan Lettra yang masih kosong. Salin dulu isinya kalau masih diperlukan.")}</p>
                  <button className="btn-danger" onClick={async () => {
                    setSieveError("");
                    try {
                      await backend.sieveSave([], true);
                      setSieve({ rules: [], editable: true, otherActive: null, raw: null });
                      setSieveRules([]);
                      setSieveSaved(true);
                    } catch (e) { setSieveError(String(e)); }
                  }}>{t("Ya, ganti")}</button>
                  <button className="btn-line" onClick={() => setAskForeign(false)}>{t("Batal")}</button>
                  </div>}
                  {sieveError && <p className="error" role="alert">{sieveError}</p>}
                </>
              )}
              {sieve?.editable && (
                <>
                  {sieve.local && <p className="note">{t("Aturan ini disimpan di komputer ini dan hanya bekerja selama Lettra terbuka.")}{caps?.pimLocal && ` ${t("Email yang dibuang langsung dihapus, karena akun POP3 tidak punya folder Sampah.")}`}</p>}
                  {sieveRules.length === 0 && <p className="note">{t("Belum ada aturan.")}</p>}
                  {sieveRules.map((rule, index) => (
                    <div key={rule.id} className="rule-list-item">
                      <label className="cal-check">
                        <input type="checkbox" checked={rule.enabled} aria-label={t("Aktifkan {name}", { name: rule.name })}
                          onChange={(e) => {
                            setSieveRules((old) => old.map((r, i) => (i === index ? { ...r, enabled: e.target.checked } : r)));
                            setSieveDirty(true); setSieveSaved(false);
                          }} />
                      </label>
                      <div className="rule-list-text">
                        <b>{rule.name}</b>
                        <small>{t("Syarat: {n}", { n: rule.conditions.length })} · {t("Tindakan: {n}", { n: rule.actions.length })}</small>
                      </div>
                      <button className="icon-btn" aria-label={t("Naikkan {name}", { name: rule.name })} disabled={index === 0}
                        onClick={() => {
                          setSieveRules((old) => {
                            const next = [...old];
                            [next[index - 1], next[index]] = [next[index], next[index - 1]];
                            return next;
                          });
                          setSieveDirty(true); setSieveSaved(false);
                        }}>↑</button>
                      <button className="icon-btn" aria-label={t("Turunkan {name}", { name: rule.name })} disabled={index === sieveRules.length - 1}
                        onClick={() => {
                          setSieveRules((old) => {
                            const next = [...old];
                            [next[index + 1], next[index]] = [next[index], next[index + 1]];
                            return next;
                          });
                          setSieveDirty(true); setSieveSaved(false);
                        }}>↓</button>
                      <button className="link" onClick={() => setEditing(rule)}>{t("Ubah")}</button>
                      <button className="link danger" onClick={() => {
                        setSieveRules((old) => old.filter((_, i) => i !== index));
                        setSieveDirty(true); setSieveSaved(false);
                      }}>{t("Hapus")}</button>
                    </div>
                  ))}
                  <div className="row">
                    <button className="btn-line inline" onClick={() => setEditing({
                      id: `r${Date.now().toString(36)}`, name: "", enabled: true, matchAll: true, conditions: [], actions: [], stop: false,
                    })}>{t("Tambah aturan")}</button>
                    <button className="btn-dark inline" disabled={!sieveDirty} onClick={async () => {
                      setSieveError("");
                      try {
                        await backend.sieveSave(sieveRules, false);
                        sieveDone();
                      } catch (e) {
                        const pesan = String(e);
                        if (pesan.startsWith("OTHER_ACTIVE:")) { setAskReplace(pesan.slice(13)); return; }
                        setSieveError(pesan);
                      }
                    }}>{t("Simpan")}</button>
                    {sieveSaved && <span className="note" role="status">{t("Tersimpan")}</span>}
                  </div>
                  {askReplace && (
                    <div className="confirm-row">
                      <p className="note">{t("Skrip lain yang aktif (")}{askReplace}{t(") akan dinonaktifkan.")}</p>
                      <button className="btn-danger" onClick={async () => {
                        try {
                          await backend.sieveSave(sieveRules, true);
                          sieveDone();
                          setSieve((old) => old && { ...old, otherActive: null });
                        } catch (e) { setSieveError(String(e)); }
                      }}>{t("Lanjutkan")}</button>
                      <button className="btn-line" onClick={() => setAskReplace(null)}>{t("Batal")}</button>
                    </div>
                  )}
                  {sieve.otherActive && !askReplace && (
                    <p className="note">{t("Skrip lain yang aktif:")}{" "}{sieve.otherActive}</p>
                  )}
                  {sieveError && <p className="error" role="alert">{sieveError}</p>}
                </>
              )}
              {editing && (
                <RuleEditor canMove={!caps?.pimLocal} rule={editing} folders={sieveFolders} labels={sieveLabels}
                  onSave={(rule) => {
                    setSieveRules((old) => (old.some((r) => r.id === rule.id) ? old.map((r) => (r.id === rule.id ? rule : r)) : [...old, rule]));
                    setSieveDirty(true); setSieveSaved(false); setEditing(null);
                  }}
                  onClose={() => setEditing(null)} />
              )}
            </section>
          )}

          {section === "penyimpanan" && (
            <section role="tabpanel" aria-label={t("Penyimpanan")}>
              <h3>{t("Penyimpanan")}</h3>
              {quotaError && <p className="error" role="alert">{quotaError}</p>}
              {!quotas && !quotaError && <p className="note">{t("Memuat…")}</p>}
              {quotas && quotas.length === 0 && <p className="note">{t("Server tidak melaporkan pemakaian penyimpanan.")}</p>}
              {quotas?.map((q) => {
                const persen = q.limit ? Math.min(100, Math.round((q.used / q.limit) * 100)) : 0;
                const warna = persen >= 95 ? "danger" : persen >= 80 ? "warn" : "ok";
                return (
                  <div key={q.name} className="quota">
                    <div className="quota-head"><b>{q.name}</b><span>{q.limit ? t("{v0} dari {v1}", { v0: formatBytes(q.used), v1: formatBytes(q.limit) }) : formatBytes(q.used)}</span></div>
                    {q.limit && <div className={`quota-bar ${warna}`}><span style={{ width: `${persen}%` }} /></div>}
                  </div>
                );
              })}
            </section>
          )}

          {section === "impor" && (
            <section role="tabpanel" aria-label={t("Impor")}>
              <h3>{t("Impor dari Outlook")}</h3>
              <PstImport backend={backend} />
            </section>
          )}

          {section === "privasi" && (
            <section role="tabpanel" aria-label={t("Privasi")}>
              <h3>{t("Privasi")}</h3>
              <p className="note">{t("Gambar dari internet di dalam email tidak dimuat otomatis, supaya pengirim tidak bisa melacak kapan email dibuka.")}</p>
              <h4 className="setting-sub">{t("Pengirim tepercaya")}</h4>
              <p className="note">{t("Gambar dari pengirim di bawah ini selalu ditampilkan. Tambahkan pengirim lewat tombol tampilkan gambar saat membaca email.")}</p>
              {trusted.length === 0 && <p className="note empty">{t("Belum ada pengirim tepercaya.")}</p>}
              {trusted.map((alamat) => (
                <div key={alamat} className="contact-item">
                  <span>{alamat}</span>
                  <button className="link" onClick={() => {
                    backend.trustSender(alamat, false).then(setTrusted).catch((e) => setError(String(e)));
                  }}>{t("Hapus")}</button>
                </div>
              ))}
              {error && <p className="error" role="alert">{error}</p>}
            </section>
          )}

          {section === "enkripsi" && <KeySettings backend={backend} />}

          {section === "libur" && (
            <section role="tabpanel" aria-label={t("Balasan otomatis")}>
              <h3>{t("Balasan otomatis")}</h3>
              <p className="note">{t("Dikirim ke orang yang mengirim email selama tanggal yang dipilih.")}</p>
              {!liburDraft && !liburError && <p className="note">{t("Memuat…")}</p>}
              {liburError && !liburDraft && <p className="error" role="alert">{liburError}</p>}
              {liburDraft && (
                <>
                  <label className="cal-check">
                    <input type="checkbox" checked={liburDraft.enabled} aria-label={t("Aktifkan balasan otomatis")}
                      onChange={(e) => { setLiburDraft({ ...liburDraft, enabled: e.target.checked }); setLiburSaved(false); }} />
                    
                    {t("Aktifkan")}
                  </label>
                  <div className="setting-row">
                    <label htmlFor="libur-subject">{t("Subjek")}</label>
                    <input id="libur-subject" value={liburDraft.subject} maxLength={200}
                      onChange={(e) => { setLiburDraft({ ...liburDraft, subject: e.target.value }); setLiburSaved(false); }} />
                  </div>
                  <div className="setting-row stack">
                    <label htmlFor="libur-body">{t("Isi pesan")}</label>
                    <textarea id="libur-body" rows={5} maxLength={5000} value={liburDraft.textBody}
                      onChange={(e) => { setLiburDraft({ ...liburDraft, textBody: e.target.value }); setLiburSaved(false); }} />
                  </div>
                  <p className="note">{liburDraft.textBody.length}{t("/5000 karakter")}</p>
                  <div className="cal-row">
                    <div className="setting-row">
                      <label htmlFor="libur-from">{t("Mulai")}</label>
                      <input id="libur-from" type="date" value={utcToDay(liburDraft.fromDate, false)}
                        onChange={(e) => { setLiburDraft({ ...liburDraft, fromDate: dayToUtc(e.target.value, false) }); setLiburSaved(false); }} />
                    </div>
                    <div className="setting-row">
                      <label htmlFor="libur-to">{t("Selesai")}</label>
                      <input id="libur-to" type="date" value={utcToDay(liburDraft.toDate, true)}
                        onChange={(e) => { setLiburDraft({ ...liburDraft, toDate: dayToUtc(e.target.value, true) }); setLiburSaved(false); }} />
                    </div>
                  </div>
                  {liburError && <p className="error" role="alert">{liburError}</p>}
                  <div className="row">
                    <button className="btn-dark inline" disabled={liburBusy} onClick={() => void simpanLibur()}>{t("Simpan")}</button>
                    {liburSaved && <span className="note" role="status">{t("Tersimpan")}</span>}
                  </div>
                </>
              )}
            </section>
          )}

          {section === "notifikasi" && (
            <section role="tabpanel" aria-label={t("Notifikasi")}>
              <h3>{t("Notifikasi")}</h3>
              <p className="note">{t("Lettra menampilkan notifikasi untuk email baru di Kotak Masuk. Izin notifikasi diatur oleh sistem operasi, bukan oleh aplikasi ini.")}</p>
              {error && <p className="error" role="alert">{error}</p>}
              <NotificationStatus backend={backend} />
              <button className="btn-line inline" disabled={!backend.live} aria-describedby={backend.live ? undefined : "notif-demo"}
                onClick={() => backend.openNotificationSettings().catch((e) => setError(String(e)))}>
                {t("Buka pengaturan notifikasi")}
              </button>
              {!backend.live && <p className="note" id="notif-demo">{t("Tidak tersedia di mode contoh.")}</p>}
            </section>
          )}

          {section === "tentang" && (
            <section role="tabpanel" aria-label={t("Tentang")}>
              <h3>{t("Tentang Lettra")}</h3>
              <dl className="facts">
                <dt>{t("Versi")}</dt><dd>{version || "…"}</dd>
                <dt>{t("Lisensi")}</dt><dd>{t("MIT")}</dd>
                <dt>{t("Kode")}</dt>
                <dd><button className="link" onClick={() => backend.openLink(REPO).catch((e) => setError(String(e)))}>{t("github.com/afatyoo/Lettra")}</button></dd>
              </dl>
              {fromRepo && <p className="note">{t("Pembaruan Lettra datang lewat pengelola paket sistem Anda, bersama aplikasi lain.")}</p>}
              {inDesktopApp() && !fromRepo && (
                <div className="update-box">
                  {upd.state === "available" && upd.update ? (
                    <>
                      <p><b>{t("Versi {v} tersedia.", { v: upd.update.version })}</b></p>
                      <button className="btn-dark inline" onClick={() => {
                        const u = upd.update!;
                        setUpd({ state: "installing", update: u, progress: 0 });
                        u.install((p) => setUpd({ state: "installing", update: u, progress: p }))
                          .catch((e) => setUpd({ state: "error", message: String(e) }));
                      }}>{t("Perbarui dan mulai ulang")}</button>
                    </>
                  ) : upd.state === "installing" ? (
                    <p className="note" role="status">{t("Mengunduh pembaruan…")} {upd.progress != null ? `${Math.round(upd.progress * 100)}%` : ""}</p>
                  ) : (
                    <>
                      <button className="btn-line inline" disabled={upd.state === "checking"} onClick={checkNow}>{upd.state === "checking" ? t("Memeriksa…") : t("Periksa pembaruan")}</button>
                      {upd.state === "none" && <span className="note" role="status">{t("Lettra sudah versi terbaru.")}</span>}
                    </>
                  )}
                  {upd.state === "error" && <p className="error" role="alert">{t("Gagal memeriksa pembaruan: {m}", { m: upd.message ?? "" })}</p>}
                  <label className="cal-check">
                    <input type="checkbox" checked={beta} aria-describedby="beta-note" disabled={upd.state === "checking" || upd.state === "installing"}
                      onChange={(e) => { setBeta(e.target.checked); setFollowsBeta(e.target.checked); checkNow(); }} />
                    {t("Ikut versi beta")}
                  </label>
                  <p className="note" id="beta-note">{t("Versi beta membawa fitur baru lebih awal dan bisa masih bermasalah. Kalau dimatikan, versi yang terpasang tetap dipakai sampai ada versi stabil yang lebih baru.")}</p>
                </div>
              )}
              {error && <p className="error" role="alert">{error}</p>}
            </section>
          )}
        </div>
      </div>
    </div>
  );
}
