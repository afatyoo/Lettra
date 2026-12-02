import { useCallback, useEffect, useState } from "react";
import { IconAddressBook, IconMail, IconPencil, IconPhone, IconPlus, IconSearch, IconTrash, IconX } from "@tabler/icons-react";
import type { Backend, Contact, ContactInput, Labeled } from "../data/backend";
import { Avatar } from "./Reader";

const LABELS: { value: string; text: string }[] = [
  { value: "work", text: "Kerja" },
  { value: "private", text: "Pribadi" },
  { value: "other", text: "Lainnya" },
];

const emptyInput: ContactInput = { id: null, name: "", emails: [{ value: "", label: "work" }], phones: [], organization: "" };

function labelText(label?: string | null) {
  return LABELS.find((l) => l.value === label)?.text ?? "Lainnya";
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
          <select value={row.label ?? "other"} aria-label={`Label ${title} ${index + 1}`}
            onChange={(e) => onChange(field, rows.map((r, i) => (i === index ? { ...r, label: e.target.value } : r)))}>
            {LABELS.map((l) => <option key={l.value} value={l.value}>{l.text}</option>)}
          </select>
          <button type="button" className="icon-btn" aria-label={`Hapus ${title} ${index + 1}`}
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

export function Contacts({ backend, onCompose }: { backend: Backend; onCompose: (email: string) => void }) {
  const [query, setQuery] = useState("");
  const [list, setList] = useState<Contact[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [form, setForm] = useState<ContactInput | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);

  const load = useCallback((q: string) => {
    backend.contacts(q).then(setList).catch((e) => setError(String(e)));
  }, [backend]);

  useEffect(() => {
    const t = setTimeout(() => load(query.trim()), query ? 200 : 0);
    return () => clearTimeout(t);
  }, [query, load]);

  useEffect(() => {
    const off = backend.subscribe(() => load(query.trim()), () => {});
    return () => { off(); };
  }, [backend, load, query]);

  const selected = list.find((c) => c.id === selectedId) ?? null;

  function startNew() {
    setForm({ ...emptyInput, emails: [{ value: "", label: "work" }], phones: [] });
    setError("");
    setConfirm(false);
  }

  function startEdit(c: Contact) {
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
    if (!form.name.trim() && emails.length === 0) {
      setError("Isi nama atau alamat email");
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

  return (
    <section className="contacts" aria-label="Kontak">
      <div className="contacts-list">
        <div className="bar">
          <label className="search">
            <IconSearch size={16} />
            <input placeholder="Cari kontak…" value={query} aria-label="Cari kontak" onChange={(e) => setQuery(e.target.value)} />
            {query && <button aria-label="Hapus pencarian" onClick={() => setQuery("")}><IconX size={14} /></button>}
          </label>
          <button className="btn-line" onClick={startNew}><IconPlus size={15} /> Kontak baru</button>
        </div>
        <div className="contacts-scroll">
          {list.length === 0 && <p className="note">{query ? "Tidak ada kontak yang cocok." : "Belum ada kontak."}</p>}
          {list.map((c) => (
            <button key={c.id} className={`contact-card ${c.id === selectedId ? "selected" : ""}`} onClick={() => { setSelectedId(c.id); setForm(null); setConfirm(false); setError(""); }}>
              <Avatar name={c.name || c.emails[0]?.value || "?"} size={32} />
              <span className="contact-card-text">
                <b>{c.name || c.emails[0]?.value || "(tanpa nama)"}</b>
                <small>{c.emails[0]?.value ?? c.organization}</small>
              </span>
            </button>
          ))}
        </div>
      </div>

      <div className="contacts-detail">
        {error && !form && <p className="error" role="alert">{error}</p>}
        {form ? (
          <div className="contact-form">
            <h2>{form.id ? "Ubah kontak" : "Kontak baru"}</h2>
            <div className="field">
              <label htmlFor="contact-name">Nama</label>
              <input id="contact-name" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
            </div>
            <div className="field">
              <label htmlFor="contact-org">Organisasi</label>
              <input id="contact-org" value={form.organization} onChange={(e) => setForm({ ...form, organization: e.target.value })} />
            </div>
            <Rows title="Email" rows={form.emails} field="emails" add="Tambah email" onChange={change} />
            <Rows title="Telepon" rows={form.phones} field="phones" add="Tambah telepon" onChange={change} />
            {error && <p className="error" role="alert">{error}</p>}
            <div className="contact-form-foot">
              <button className="btn-dark" disabled={busy} onClick={() => void save()}>Simpan</button>
              <button className="btn-line" disabled={busy} onClick={() => { setForm(null); setError(""); }}>Batal</button>
            </div>
          </div>
        ) : selected ? (
          <div className="contact-view">
            <div className="contact-head">
              <Avatar name={selected.name || selected.emails[0]?.value || "?"} size={44} />
              <div>
                <h2>{selected.name || selected.emails[0]?.value || "(tanpa nama)"}</h2>
                {selected.organization && <small>{selected.organization}</small>}
              </div>
            </div>
            {selected.emails.length > 0 && (
              <div className="contact-block">
                <div className="contact-block-head"><IconMail size={14} /> Email</div>
                {selected.emails.map((e) => (
                  <div className="contact-item" key={e.value}>
                    <span>{e.value}</span>
                    <small>{labelText(e.label)}</small>
                    <button className="link" onClick={() => onCompose(e.value)}>Kirim email</button>
                  </div>
                ))}
              </div>
            )}
            {selected.phones.length > 0 && (
              <div className="contact-block">
                <div className="contact-block-head"><IconPhone size={14} /> Telepon</div>
                {selected.phones.map((p) => (
                  <div className="contact-item" key={p.value}>
                    <span>{p.value}</span>
                    <small>{labelText(p.label)}</small>
                  </div>
                ))}
              </div>
            )}
            <div className="contact-actions">
              <button className="btn-line" onClick={() => startEdit(selected)}><IconPencil size={14} /> Ubah</button>
              {confirm ? (
                <>
                  <span className="note">Yakin hapus?</span>
                  <button className="btn-line danger" disabled={busy} onClick={() => void remove(selected)}>Ya, hapus</button>
                  <button className="btn-line" onClick={() => setConfirm(false)}>Batal</button>
                </>
              ) : (
                <button className="btn-line" onClick={() => setConfirm(true)}><IconTrash size={14} /> Hapus</button>
              )}
            </div>
          </div>
        ) : (
          <div className="placeholder"><div><IconAddressBook size={44} stroke={1.2} /><p>Pilih kontak untuk dilihat</p></div></div>
        )}
      </div>
    </section>
  );
}
