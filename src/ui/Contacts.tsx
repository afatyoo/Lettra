import type { ReactNode } from "react";
import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import { IconAddressBook, IconBuilding, IconDownload, IconGitMerge, IconMail, IconPencil, IconPhone, IconPlus, IconSearch, IconTrash, IconUpload, IconUsers, IconX } from "@tabler/icons-react";
import type { Backend, Contact, ContactInput, Labeled } from "../data/backend";
import { Avatar } from "./Reader";
import { GroupForm, GroupView } from "./ContactGroups";
import { MergeContacts } from "./MergeContacts";
import { t } from "../i18n";
import "./contacts.css";

type Tab = "individual" | "group";

/** Isi berkas sebagai base64, dipotong per bagian supaya berkas besar tidak memenuhi tumpukan. */
export async function fileToBase64(file: File): Promise<string> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let bin = "";
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}

const LABELS: { value: string; text: string }[] = [
  { value: "work", text: "Kerja" },
  { value: "private", text: "Pribadi" },
  { value: "other", text: "Lainnya" },
];

const emptyInput: ContactInput = { id: null, name: "", emails: [{ value: "", label: "work" }], phones: [], organization: "" };

function labelText(label?: string | null) {
  return t(LABELS.find((l) => l.value === label)?.text ?? "Lainnya");
}

/** Huruf kepala untuk daftar orang; angka, simbol, dan tanpa nama masuk "#". */
function letterOf(c: Contact) {
  const first = [...c.name.trim()][0]?.toUpperCase() ?? "";
  return /\p{L}/u.test(first) ? first : "#";
}

/** Satu baris isian berulang (email atau telepon). */
function Rows({ title, rows, field, add, onChange }: {
  title: string;
  rows: Labeled[];
  field: "emails" | "phones";
  add: string;
  onChange: (field: "emails" | "phones", rows: Labeled[]) => void;
}) {
  return (
    <div className="contact-rows">
      <div className="contact-rows-head">{title}</div>
      {rows.map((row, index) => (
        <div className="contact-row" key={`${field}-${index}`}>
          <input value={row.value} aria-label={`${title} ${index + 1}`}
            placeholder={field === "emails" ? "nama@contoh.test" : "+62 812 0000 0000"}
            onChange={(e) => onChange(field, rows.map((r, i) => (i === index ? { ...r, value: e.target.value } : r)))} />
          <select value={row.label ?? "other"} aria-label={t("Label {title} {v1}", { title, v1: index + 1 })}
            onChange={(e) => onChange(field, rows.map((r, i) => (i === index ? { ...r, label: e.target.value } : r)))}>
            {LABELS.map((l) => <option key={l.value} value={l.value}>{t(l.text)}</option>)}
          </select>
          <button type="button" className="icon-btn" aria-label={t("Hapus {title} {v1}", { title, v1: index + 1 })}
            onClick={() => onChange(field, rows.filter((_, i) => i !== index))}>
            <IconX size={14} />
          </button>
        </div>
      ))}
      <button type="button" className="link" onClick={() => onChange(field, [...rows, { value: "", label: field === "emails" ? "work" : "private" }])}>
        <IconPlus size={13} /> {add}
      </button>
    </div>
  );
}

export function Contacts({ backend, readOnly = false, onCompose, empty }: { /** Isi panel kanan selama belum ada kontak dipilih. */ empty?: ReactNode; backend: Backend; /** Tidak ada kontak yang bisa diubah (akun IMAP). */ readOnly?: boolean; onCompose: (email: string) => void }) {
  const [query, setQuery] = useState("");
  const [list, setList] = useState<Contact[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [form, setForm] = useState<ContactInput | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [tab, setTab] = useState<Tab>("individual");
  // Tab asal isi daftar sekarang; null sebelum muatan pertama selesai.
  const [listTab, setListTab] = useState<Tab | null>(null);
  const [people, setPeople] = useState<Contact[]>([]);
  const [dupes, setDupes] = useState<Contact[][]>([]);
  const [merging, setMerging] = useState(false);
  const [notice, setNotice] = useState("");
  const [exportUrl, setExportUrl] = useState<string | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  const load = useCallback((q: string) => {
    backend.contacts(q, tab).then((found) => { setList(found); setListTab(tab); }).catch((e) => setError(String(e)));
    backend.contacts("", "individual").then(setPeople).catch(() => {});
    Promise.resolve().then(() => backend.duplicates()).then(setDupes).catch(() => {});
  }, [backend, tab]);

  useEffect(() => () => { if (exportUrl) URL.revokeObjectURL(exportUrl); }, [exportUrl]);

  useEffect(() => {
    const timer = setTimeout(() => load(query.trim()), query ? 200 : 0);
    return () => clearTimeout(timer);
  }, [query, load]);

  useEffect(() => {
    const off = backend.subscribe(() => load(query.trim()), () => {});
    return () => { off(); };
  }, [backend, load, query]);

  // Selama daftar tab baru belum datang, pakai data orang supaya rincian tidak berkedip kosong.
  const selected = list.find((c) => c.id === selectedId)
    ?? (listTab !== tab ? people.find((c) => c.id === selectedId) : undefined) ?? null;

  // Satu buku alamat bisa dikunci server walau yang lain boleh diubah.
  const locked = readOnly || !!selected?.readOnly;

  function startNew() {
    if (tab === "group") {
      setForm({ id: null, name: "", emails: [], phones: [], organization: "", kind: "group", members: [] });
      setError("");
      setConfirm(false);
      return;
    }
    setForm({ ...emptyInput, emails: [{ value: "", label: "work" }], phones: [] });
    setError("");
    setConfirm(false);
  }

  function startEdit(c: Contact) {
    if (c.kind === "group") {
      setForm({ id: c.id, name: c.name, emails: [], phones: [], organization: "", kind: "group", members: c.members ?? [] });
      setError("");
      setConfirm(false);
      return;
    }
    setForm({ id: c.id, name: c.name, emails: c.emails.length ? c.emails : [{ value: "", label: "work" }], phones: c.phones, organization: c.organization });
    setError("");
    setConfirm(false);
  }

  function change(field: "emails" | "phones", rows: Labeled[]) {
    setForm((f) => (f ? { ...f, [field]: rows } : f));
  }

  async function save() {
    if (!form) return;
    // Periksa yang paling sering salah sebelum menunggu jawaban server.
    const emails = form.emails.map((e) => e.value.trim()).filter(Boolean);
    if (form.kind === "group" && !form.name.trim()) {
      setError(t("Nama grup harus diisi"));
      return;
    }
    if (form.kind !== "group" && !form.name.trim() && emails.length === 0) {
      setError(t("Isi nama atau alamat email"));
      return;
    }
    setBusy(true);
    setError("");
    try {
      const saved = await backend.saveContact(form);
      setForm(null);
      setSelectedId(saved.id);
      load(query.trim());
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function remove(c: Contact) {
    setBusy(true);
    setError("");
    try {
      await backend.deleteContact(c.id);
      setConfirm(false);
      setSelectedId(null);
      load(query.trim());
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function impor(file: File) {
    setNotice("");
    setError("");
    if (file.size > 2 * 1024 * 1024) { setError(t("Berkas paling besar 2 MB")); return; }
    setBusy(true);
    try {
      const r = await backend.importVcf(await fileToBase64(file));
      setNotice(r.skipped ? t("{created} kontak diimpor, {skipped} dilewati.", { created: r.created, skipped: r.skipped }) : t("{created} kontak diimpor.", { created: r.created }));
      load(query.trim());
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
      if (fileRef.current) fileRef.current.value = "";
    }
  }

  async function ekspor() {
    setNotice("");
    setError("");
    try {
      const text = await backend.exportVcf();
      if (!text) { setNotice(t("Belum ada kontak untuk diekspor.")); return; }
      const url = URL.createObjectURL(new Blob([text], { type: "text/vcard" }));
      setExportUrl(url);
      const a = document.createElement("a");
      a.href = url;
      a.download = "kontak.vcf";
      document.body.appendChild(a);
      a.click();
      a.remove();
      setNotice(t("{v0} kontak diekspor ke kontak.vcf.", { v0: text.match(/BEGIN:VCARD/g)?.length ?? 0 }));
    } catch (e) {
      setError(String(e));
    }
  }

  function pilihTab(next: Tab) {
    setTab(next);
    setSelectedId(null);
    setForm(null);
    setConfirm(false);
    setError("");
  }

  return (
    <section className="contacts" aria-label={t("Kontak")}>
      <div className="contacts-list">
        <div className="bar">
          <label className="search">
            <IconSearch size={16} />
            <input placeholder={t("Cari kontak…")} value={query} aria-label={t("Cari kontak")} onChange={(e) => setQuery(e.target.value)} />
            {query && <button aria-label={t("Hapus pencarian")} onClick={() => setQuery("")}><IconX size={14} /></button>}
          </label>
          {!readOnly && <button className="btn-line" onClick={startNew}><IconPlus size={15} /> {tab === "group" ? t("Grup baru") : t("Kontak baru")}</button>}
        </div>
        <div className="contacts-tools">
          <div className={`contact-seg ${tab === "group" ? "second" : ""}`} role="group" aria-label={t("Jenis kontak")}>
            <span className="contact-seg-thumb" aria-hidden="true" />
            <button className={tab === "individual" ? "on" : ""} aria-pressed={tab === "individual"} onClick={() => pilihTab("individual")}>{t("Orang")}</button>
            <button className={tab === "group" ? "on" : ""} aria-pressed={tab === "group"} onClick={() => pilihTab("group")}>{t("Grup")}</button>
          </div>
          <span className="grow" />
          {!readOnly && <button className="icon-btn" aria-label={t("Impor vCard")} title={t("Impor vCard")} disabled={busy} onClick={() => fileRef.current?.click()}><IconUpload size={16} /></button>}
          <input ref={fileRef} type="file" accept=".vcf,text/vcard" hidden data-testid="vcf-input"
            onChange={(e) => { const f = e.target.files?.[0]; if (f) void impor(f); }} />
          <button className="icon-btn" aria-label={t("Ekspor vCard")} title={t("Ekspor vCard")} onClick={() => void ekspor()}><IconDownload size={16} /></button>
          {!readOnly && <button className="icon-btn merge-btn" aria-label={dupes.length ? t("Gabungkan duplikat ({length})", { length: dupes.length }) : t("Gabungkan duplikat")} title={t("Gabungkan duplikat")}
            onClick={() => setMerging(true)}>
            <IconGitMerge size={16} />{dupes.length > 0 && <span className="count">{dupes.length}</span>}
          </button>}
        </div>
        {notice && <p className="note contacts-notice" role="status">{notice}</p>}
        <div className="contacts-scroll">
          {/* Key per tab: daftar masuk halus saat tab berganti, bukan saat mencari. */}
          <div className="contacts-items" key={listTab ?? "awal"}>
          {listTab && list.length === 0 && (
            <div className="contacts-empty">
              {query ? <IconSearch size={26} stroke={1.4} /> : listTab === "group" ? <IconUsers size={26} stroke={1.4} /> : <IconAddressBook size={26} stroke={1.4} />}
              <p>{query ? t("Tidak ada yang cocok.") : listTab === "group" ? t("Belum ada grup.") : t("Belum ada kontak.")}</p>
            </div>
          )}
          {list.map((c, i) => (
            <Fragment key={c.id}>
            {c.kind !== "group" && (i === 0 || letterOf(list[i - 1]) !== letterOf(c)) && <div className="contact-letter" aria-hidden="true">{letterOf(c)}</div>}
            <button className={`contact-card ${c.id === selectedId ? "selected" : ""}`} onClick={() => { setSelectedId(c.id); setForm(null); setConfirm(false); setError(""); }}>
              {c.kind === "group" ? <span className="group-icon"><IconUsers size={16} /></span> : <Avatar name={c.name || c.emails[0]?.value || "?"} size={32} />}
              <span className="contact-card-text">
                <b>{c.name || c.emails[0]?.value || t("(tanpa nama)")}</b>
                <small>{c.kind === "group" ? t("{v0} anggota", { v0: c.members?.length ?? 0 }) : c.emails[0]?.value ?? c.organization}</small>
              </span>
            </button>
            </Fragment>
          ))}
          </div>
        </div>
      </div>

      <div className="contacts-detail">
        {error && !form && <p className="error" role="alert">{error}</p>}
        {form && form.kind === "group" ? (
          <GroupForm key={`form-${form.id ?? "baru"}`} form={form} people={people} busy={busy} error={error} onChange={setForm}
            onSave={() => void save()} onCancel={() => { setForm(null); setError(""); }} />
        ) : form ? (
          <div className="contact-form" key={`form-${form.id ?? "baru"}`}>
            <h2>{form.id ? t("Ubah kontak") : t("Kontak baru")}</h2>
            <div className="field">
              <label htmlFor="contact-name">{t("Nama")}</label>
              <input id="contact-name" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
            </div>
            <div className="field">
              <label htmlFor="contact-org">{t("Organisasi")}</label>
              <input id="contact-org" value={form.organization} onChange={(e) => setForm({ ...form, organization: e.target.value })} />
            </div>
            <Rows title={t("Email")} rows={form.emails} field="emails" add={t("Tambah email")} onChange={change} />
            <Rows title={t("Telepon")} rows={form.phones} field="phones" add={t("Tambah telepon")} onChange={change} />
            {error && <p className="error" role="alert">{error}</p>}
            <div className="contact-form-foot">
              <button className="btn-dark" disabled={busy} onClick={() => void save()}>{t("Simpan")}</button>
              <button className="btn-line" disabled={busy} onClick={() => { setForm(null); setError(""); }}>{t("Batal")}</button>
            </div>
          </div>
        ) : selected && selected.kind === "group" ? (
          <GroupView key={selected.id} group={selected} readOnly={locked} people={people} busy={busy} confirm={confirm} onCompose={onCompose}
            onOpen={(c) => { pilihTab("individual"); setSelectedId(c.id); }}
            onEdit={() => startEdit(selected)} onConfirm={setConfirm} onDelete={() => void remove(selected)} />
        ) : selected ? (
          <div className="contact-view" key={selected.id}>
            <div className="contact-head">
              <Avatar name={selected.name || selected.emails[0]?.value || "?"} size={64} />
              <div>
                <h2>{selected.name || selected.emails[0]?.value || t("(tanpa nama)")}</h2>
                {selected.organization && <small><IconBuilding size={14} aria-hidden="true" />{selected.organization}</small>}
              </div>
            <div className="contact-actions">
              {selected.emails[0] && <button className="btn-dark" onClick={() => onCompose(selected.emails[0].value)}><IconMail size={14} /> {" "}{t("Kirim email")}</button>}
              {!locked && <button className="btn-line" onClick={() => startEdit(selected)}><IconPencil size={14} /> {" "}{t("Ubah")}</button>}
              {locked ? <span className="note">{t("Hanya bisa dibaca")}</span> : confirm ? (
                <span className="contact-confirm">
                  <span className="note">{t("Yakin hapus?")}</span>
                  <button className="btn-line danger" disabled={busy} onClick={() => void remove(selected)}>{t("Ya, hapus")}</button>
                  <button className="btn-line" onClick={() => setConfirm(false)}>{t("Batal")}</button>
                </span>
              ) : (
                <button className="btn-line" onClick={() => setConfirm(true)}><IconTrash size={14} /> {" "}{t("Hapus")}</button>
              )}
            </div>
            </div>
            {selected.emails.length > 0 && (
              <div className="contact-block">
                <div className="contact-block-head"><IconMail size={14} /> {" "}{t("Email")}</div>
                <div className="contact-items">
                {selected.emails.map((e) => (
                  <div className="contact-item" key={e.value}>
                    <span>{e.value}</span>
                    <small>{labelText(e.label)}</small>
                    <button className="icon-btn" aria-label={t("Kirim email ke {alamat}", { alamat: e.value })} title={t("Kirim email ke {alamat}", { alamat: e.value })} onClick={() => onCompose(e.value)}><IconMail size={15} /></button>
                  </div>
                ))}
                </div>
              </div>
            )}
            {selected.phones.length > 0 && (
              <div className="contact-block">
                <div className="contact-block-head"><IconPhone size={14} /> {" "}{t("Telepon")}</div>
                <div className="contact-items">
                {selected.phones.map((p) => (
                  <div className="contact-item" key={p.value}>
                    <span>{p.value}</span>
                    <small>{labelText(p.label)}</small>
                  </div>
                ))}
                </div>
              </div>
            )}
          </div>
        ) : (
          empty ?? <div className="placeholder"><div><IconAddressBook size={44} stroke={1.2} /><p>{t("Pilih kontak untuk dilihat")}</p></div></div>
        )}
      </div>
      {merging && (
        <MergeContacts backend={backend} groups={dupes} onClose={() => setMerging(false)}
          onMerged={() => { setNotice(t("Kontak digabungkan.")); load(query.trim()); backend.duplicates().then((d) => { setDupes(d); if (d.length === 0) setMerging(false); }).catch(() => {}); }} />
      )}
    </section>
  );
}
