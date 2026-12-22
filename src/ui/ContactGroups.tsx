import { useMemo, useState } from "react";
import { IconMail, IconPencil, IconSearch, IconTrash, IconUsers } from "@tabler/icons-react";
import type { Contact, ContactInput } from "../data/backend";
import { Avatar } from "./Reader";
import { t } from "../i18n";

/** Anggota grup sebagai kontak orang (uid yang tidak ditemukan dilewati). */
export function groupMembers(group: Contact, people: Contact[]): Contact[] {
  const uids = new Set(group.members ?? []);
  return people.filter((p) => p.uid && uids.has(p.uid));
}

/** Email pertama tiap anggota, dan nama anggota yang tidak punya email. */
export function groupAddresses(members: Contact[]): { addresses: string[]; missing: string[] } {
  const addresses: string[] = [];
  const missing: string[] = [];
  for (const m of members) {
    const first = m.emails.find((e) => e.value.trim())?.value.trim();
    if (first) addresses.push(first);
    else missing.push(m.name || t("(tanpa nama)"));
  }
  return { addresses, missing };
}

export function GroupView({ group, readOnly = false, people, busy, confirm, onOpen, onCompose, onEdit, onConfirm, onDelete }: {
  group: Contact;
  readOnly?: boolean;
  people: Contact[];
  busy: boolean;
  confirm: boolean;
  onOpen: (c: Contact) => void;
  onCompose: (to: string) => void;
  onEdit: () => void;
  onConfirm: (on: boolean) => void;
  onDelete: () => void;
}) {
  const members = groupMembers(group, people);
  const { addresses, missing } = groupAddresses(members);
  return (
    <div className="contact-view">
      <div className="contact-head">
        <span className="group-icon"><IconUsers size={28} stroke={1.6} /></span>
        <div>
          <h2>{group.name}</h2>
          <small>{members.length} {" "}{t("anggota")}</small>
        </div>
        <div className="contact-actions">
          <button className="btn-dark" disabled={addresses.length === 0} onClick={() => onCompose(addresses.join(", "))}><IconMail size={14} /> {" "}{t("Kirim email ke grup")}</button>
          {!readOnly && <button className="btn-line" onClick={onEdit}><IconPencil size={14} /> {" "}{t("Ubah")}</button>}
          {readOnly ? <span className="note">{t("Hanya bisa dibaca")}</span> : confirm ? (
            <span className="contact-confirm">
              <span className="note">{t("Yakin hapus grup?")}</span>
              <button className="btn-line danger" disabled={busy} onClick={onDelete}>{t("Ya, hapus")}</button>
              <button className="btn-line" onClick={() => onConfirm(false)}>{t("Batal")}</button>
            </span>
          ) : (
            <button className="btn-line" onClick={() => onConfirm(true)}><IconTrash size={14} /> {" "}{t("Hapus")}</button>
          )}
        </div>
      </div>
      <div className="contact-block">
        <div className="contact-block-head"><IconUsers size={14} /> {" "}{t("Anggota")}</div>
        {members.length === 0 && <p className="note">{t("Grup ini belum punya anggota.")}</p>}
        {members.length > 0 && <div className="contact-items">{members.map((m) => (
          <button key={m.id} className="contact-item group-member" onClick={() => onOpen(m)}>
            <Avatar name={m.name || m.emails[0]?.value || "?"} size={24} />
            <span>{m.name || m.emails[0]?.value || t("(tanpa nama)")}</span>
            <small>{m.emails[0]?.value ?? t("tanpa email")}</small>
          </button>
        ))}</div>}
      </div>
      {missing.length > 0 && <p className="note">{t("Tanpa alamat email, tidak ikut dikirimi:")}{" "}{missing.join(", ")}.</p>}
    </div>
  );
}

export function GroupForm({ form, people, busy, error, onChange, onSave, onCancel }: {
  form: ContactInput;
  people: Contact[];
  busy: boolean;
  error: string;
  onChange: (f: ContactInput) => void;
  onSave: () => void;
  onCancel: () => void;
}) {
  const [cari, setCari] = useState("");
  const chosen = new Set(form.members ?? []);
  const shown = useMemo(() => {
    const q = cari.trim().toLowerCase();
    const withUid = people.filter((p) => p.uid);
    if (!q) return withUid;
    return withUid.filter((p) => [p.name, ...p.emails.map((e) => e.value)].some((v) => v.toLowerCase().includes(q)));
  }, [people, cari]);

  function toggle(uid: string, on: boolean) {
    const next = new Set(chosen);
    if (on) next.add(uid); else next.delete(uid);
    onChange({ ...form, members: [...next] });
  }

  return (
    <div className="contact-form">
      <h2>{form.id ? t("Ubah grup") : t("Grup baru")}</h2>
      <div className="field">
        <label htmlFor="group-name">{t("Nama grup")}</label>
        <input id="group-name" value={form.name} onChange={(e) => onChange({ ...form, name: e.target.value })} />
      </div>
      <div className="contact-rows">
        <div className="contact-rows-head">{t("Anggota (")}{chosen.size})</div>
        <label className="search member-search">
          <IconSearch size={15} />
          <input placeholder={t("Cari orang…")} aria-label={t("Cari anggota")} value={cari} onChange={(e) => setCari(e.target.value)} />
        </label>
        <div className="member-list" role="group" aria-label={t("Pilih anggota")}>
          {shown.length === 0 && <p className="note">{t("Tidak ada orang yang cocok.")}</p>}
          {shown.map((p) => (
            <label key={p.id} className="member-option">
              <input type="checkbox" checked={chosen.has(p.uid!)} onChange={(e) => toggle(p.uid!, e.target.checked)} />
              <span>{p.name || p.emails[0]?.value || t("(tanpa nama)")}</span>
              <small>{p.emails[0]?.value ?? ""}</small>
            </label>
          ))}
        </div>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
      <div className="contact-form-foot">
        <button className="btn-dark" disabled={busy} onClick={onSave}>{t("Simpan")}</button>
        <button className="btn-line" disabled={busy} onClick={onCancel}>{t("Batal")}</button>
      </div>
    </div>
  );
}
