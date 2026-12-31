import { useEffect, useRef, useState } from "react";
import type { Backend, EmailKey } from "../data/backend";
import { t } from "../i18n";
import { errorText } from "../locales/errors";
import { readBase64 } from "./composeHelpers";
import { fingerprintLabel, methodName } from "./Protection";

const LOCKED = ["Berkas ini dilindungi kata sandi", "Kunci ini dilindungi kata sandi"];
const MIN_PASSWORD = 8;

type Panel = { kind: "create" } | { kind: "password"; data: string; name: string } | { kind: "backup" | "delete"; key: EmailKey } | null;

const day = (iso: string) => iso.slice(0, 10);

function state(k: EmailKey): string {
  if (k.revoked) return t("dicabut");
  if (k.expired) return t("tidak berlaku");
  return k.expires ? t("berlaku sampai {date}", { date: day(k.expires) }) : t("tanpa batas waktu");
}

/** Kunci OpenPGP dan sertifikat S/MIME: milik sendiri dan milik orang lain. */
export function KeySettings({ backend }: { backend: Backend }) {
  const [keys, setKeys] = useState<EmailKey[] | null>(null);
  const [panel, setPanel] = useState<Panel>(null);
  const [name, setName] = useState("");
  const [email, setEmail] = useState(backend.account);
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [quantum, setQuantum] = useState(false);
  const [always, setAlways] = useState(false);
  const [lookup, setLookup] = useState(false);
  const file = useRef<HTMLInputElement>(null);

  const load = () => backend.cryptKeys!().then(setKeys).catch((e) => setError(String(e)));
  useEffect(() => {
    if (!backend.cryptKeys) return;
    void load();
    backend.settings().then((s) => { setAlways(s.signAlways === "1"); setLookup(s.keyLookup === "1"); }).catch(() => {});
    backend.identities().then((l) => { if (l[0]) { setName((old) => old || l[0].name); setEmail(l[0].email || backend.account); } }).catch(() => {});
  }, [backend]);

  /** Pilihan yang gagal disimpan kembali ke semula, supaya layarnya tidak berbohong. */
  function choose(name: string, on: boolean, set: (v: boolean) => void) {
    set(on);
    setError("");
    backend.setSetting(name, on ? "1" : "").catch((e) => { set(!on); setError(errorText(e)); });
  }

  function show(next: Panel) {
    setPanel(next); setPassword(""); setAgain(""); setError(""); setNote("");
  }

  async function run(work: () => Promise<void>) {
    setBusy(true); setError(""); setNote("");
    try { await work(); } catch (e) { setError(errorText(e)); } finally { setBusy(false); }
  }

  const create = () => run(async () => {
    const key = await backend.cryptGenerate!(name, email, quantum);
    await load();
    show({ kind: "backup", key });
    setNote(t("Kunci sudah dibuat. Simpan cadangannya sekarang: kalau kunci ini hilang, email yang dienkripsi untuknya tidak bisa dibuka lagi."));
  });

  async function read(list: FileList | null) {
    const f = list?.[0];
    if (!f) return;
    const data = await readBase64(f);
    await take(data, f.name, "");
  }

  const take = (data: string, fileName: string, pw: string) => run(async () => {
    try {
      const added = await backend.cryptImport!(data, pw);
      await load();
      show(null);
      setNote(t("Tersimpan: {names}", { names: added.map((k) => k.emails[0] ?? k.name).join(", ") }));
    } catch (e) {
      const text = errorText(e);
      if (!pw && LOCKED.some((m) => errorText(m) === text)) { show({ kind: "password", data, name: fileName }); return; }
      throw e;
    }
  });

  const save = (k: EmailKey, pw: string | null) => run(async () => {
    const path = await backend.cryptExport!(k.id, pw);
    show(null);
    setNote(t("Disimpan di {p}", { p: path }));
  });

  const remove = (k: EmailKey) => run(async () => { await backend.cryptDelete!(k.id); await load(); show(null); });

  const row = (k: EmailKey) => (
    <div key={k.id} className="key-item">
      <div className="key-text">
        <b>{k.name || k.emails[0]}</b>
        <span>{k.emails.join(", ")}</span>
        <small>{methodName(k.kind)}{k.postQuantum && " + post-quantum"}, {state(k)}{k.issuer && `, ${t("diterbitkan {issuer}", { issuer: k.issuer })}`}</small>
        <small className="key-id">{fingerprintLabel(k.id)}</small>
        {k.mine && !k.canEncrypt && !k.expired && !k.revoked && <small>{t("Hanya bisa untuk tanda tangan.")}</small>}
      </div>
      <div className="key-actions">
        <button className="link" disabled={busy} onClick={() => void save(k, null)}>{t("Bagikan")}</button>
        {k.mine && <button className="link" disabled={busy} onClick={() => show({ kind: "backup", key: k })}>{t("Cadangkan")}</button>}
        <button className="link" disabled={busy} onClick={() => show({ kind: "delete", key: k })}>{t("Hapus")}</button>
      </div>
      {panel && "key" in panel && panel.key.id === k.id && (panel.kind === "delete" ? (
        <div className="confirm-row">
          <p className="note">{k.mine ? t("Email yang dienkripsi untuk kunci ini tidak bisa dibuka lagi tanpa cadangannya. Tetap hapus?") : t("Hapus kunci {name}? Anda tidak bisa mengirim email terenkripsi ke orang ini sampai kuncinya disimpan lagi.", { name: k.name || k.emails[0] })}</p>
          <button className="btn-danger" disabled={busy} onClick={() => void remove(k)}>{t("Ya, hapus")}</button>
          <button className="btn-line" onClick={() => show(null)}>{t("Batal")}</button>
        </div>
      ) : (
        <form className="key-form" onSubmit={(e) => { e.preventDefault(); if (password !== again) { setError(t("Kedua kata sandi tidak sama.")); return; } void save(k, password); }}>
          <p className="note">{t("Cadangan ini berisi kunci pribadi Anda. Lindungi dengan kata sandi, dan simpan di tempat yang aman.")}</p>
          <div className="setting-row"><label htmlFor="key-pw">{t("Kata sandi cadangan")}</label><input id="key-pw" type="password" autoFocus autoComplete="new-password" minLength={MIN_PASSWORD} required value={password} onChange={(e) => setPassword(e.target.value)} /></div>
          <div className="setting-row"><label htmlFor="key-pw2">{t("Ulangi kata sandi")}</label><input id="key-pw2" type="password" autoComplete="new-password" required value={again} onChange={(e) => setAgain(e.target.value)} /></div>
          <div className="confirm-row">
            <button className="btn-dark inline" disabled={busy || password.length < MIN_PASSWORD}>{t("Simpan cadangan")}</button>
            <button type="button" className="btn-line" onClick={() => show(null)}>{t("Nanti saja")}</button>
          </div>
        </form>
      ))}
    </div>
  );

  const mine = keys?.filter((k) => k.mine) ?? [];
  const others = keys?.filter((k) => !k.mine) ?? [];
  if (!backend.cryptKeys) return null;
  return (
    <section role="tabpanel" aria-label={t("Enkripsi")}>
      <h3>{t("Enkripsi")}</h3>
      <p className="note">{t("Tanda tangan membuktikan email benar dari Anda. Enkripsi membuat isinya hanya bisa dibaca penerima. Subjek, alamat, dan waktunya tetap terlihat oleh server.")}</p>
      {note && <p className="note" role="status">{note}</p>}
      {error && <p className="error" role="alert">{error}</p>}

      <h4 className="setting-sub">{t("Kunci saya")}</h4>
      {keys && mine.length === 0 && <p className="note empty">{t("Belum ada kunci. Buat kunci OpenPGP baru, atau impor kunci atau sertifikat S/MIME (.p12) yang sudah Anda punya.")}</p>}
      {mine.length > 0 && <div className="key-list">{mine.map(row)}</div>}
      <div className="confirm-row">
        <button className="btn-line" disabled={busy} onClick={() => show(panel?.kind === "create" ? null : { kind: "create" })}>{t("Buat kunci OpenPGP")}</button>
        <button className="btn-line" disabled={busy} onClick={() => file.current?.click()}>{t("Impor dari berkas")}</button>
        <input ref={file} type="file" hidden aria-label={t("Impor dari berkas")} accept=".asc,.gpg,.pgp,.key,.p12,.pfx,.cer,.crt,.pem,.der,.p7b,.p7c" onChange={(e) => { void read(e.target.files); e.target.value = ""; }} />
      </div>
      {panel?.kind === "create" && (
        <form className="key-form" onSubmit={(e) => { e.preventDefault(); void create(); }}>
          <div className="setting-row"><label htmlFor="key-name">{t("Nama")}</label><input id="key-name" value={name} onChange={(e) => setName(e.target.value)} /></div>
          <div className="setting-row"><label htmlFor="key-email">{t("Alamat email")}</label><input id="key-email" type="email" required value={email} onChange={(e) => setEmail(e.target.value)} /></div>
          <label className="cal-check"><input type="checkbox" checked={quantum} onChange={(e) => setQuantum(e.target.checked)} />{t("Tambah perlindungan post-quantum")}</label>
          <p className="note">{t("Melindungi isi email dari komputer kuantum di masa depan, kalau semua penerima juga memakai kunci seperti ini. Aplikasi lain yang belum mendukungnya tetap bisa mengirim ke kunci Anda dengan cara biasa. Cadangan kunci ini belum bisa diimpor ke Thunderbird.")}</p>
          <div className="confirm-row"><button className="btn-dark inline" disabled={busy}>{t("Buat kunci")}</button><button type="button" className="btn-line" onClick={() => show(null)}>{t("Batal")}</button></div>
        </form>
      )}
      {panel?.kind === "password" && (
        <form className="key-form" onSubmit={(e) => { e.preventDefault(); void take(panel.data, panel.name, password); }}>
          <div className="setting-row"><label htmlFor="key-open">{t("Kata sandi {name}", { name: panel.name })}</label><input id="key-open" type="password" autoFocus autoComplete="off" required value={password} onChange={(e) => setPassword(e.target.value)} /></div>
          <div className="confirm-row"><button className="btn-dark inline" disabled={busy}>{t("Impor")}</button><button type="button" className="btn-line" onClick={() => show(null)}>{t("Batal")}</button></div>
        </form>
      )}
      {mine.some((k) => k.canSign) && (
        <label className="cal-check"><input type="checkbox" checked={always} onChange={(e) => choose("signAlways", e.target.checked, setAlways)} />{t("Tandatangani semua email baru dari akun ini")}</label>
      )}

      <h4 className="setting-sub">{t("Kunci orang lain")}</h4>
      <p className="note">{t("Dipakai untuk mengirim email terenkripsi. Kunci pengirim juga bisa disimpan langsung dari emailnya.")}</p>
      {backend.cryptLookup && <>
        <label className="cal-check"><input type="checkbox" checked={lookup} aria-describedby="lookup-note" onChange={(e) => choose("keyLookup", e.target.checked, setLookup)} />{t("Cari kunci OpenPGP penerima di domain emailnya")}</label>
        <p className="note" id="lookup-note">{t("Saat Anda mengenkripsi email ke orang yang kuncinya belum ada, Lettra bertanya ke domain email mereka. Domain itu jadi tahu alamat yang dicari dan alamat IP Anda. Kunci yang ditemukan baru dipakai setelah Anda simpan.")}</p>
      </>}
      {keys && others.length === 0 && <p className="note empty">{t("Belum ada kunci orang lain.")}</p>}
      {others.length > 0 && <div className="key-list">{others.map(row)}</div>}
    </section>
  );
}
