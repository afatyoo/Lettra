import { useState } from "react";
import type { Folder, LabelDef, Rule, RuleAction, RuleCondition } from "../data/backend";
import { t } from "../i18n";

const FIELDS: { value: string; text: string }[] = [
  { value: "from", text: "Dari" },
  { value: "to", text: "Kepada" },
  { value: "subject", text: "Subjek" },
  { value: "hasAttachment", text: "Ada lampiran" },
  { value: "sizeOver", text: "Ukuran lebih dari (KB)" },
];

const OPS: { value: string; text: string }[] = [
  { value: "contains", text: "mengandung" },
  { value: "is", text: "sama dengan" },
  { value: "startsWith", text: "diawali" },
  { value: "endsWith", text: "diakhiri" },
];

const ACTIONS: { value: string; text: string }[] = [
  { value: "moveTo", text: "Pindahkan ke folder" },
  { value: "markRead", text: "Tandai dibaca" },
  { value: "flag", text: "Beri bintang" },
  { value: "label", text: "Beri label" },
  { value: "discard", text: "Buang" },
];

const emptyCondition = (): RuleCondition => ({ field: "from", op: "contains", value: "" });
const emptyAction = (): RuleAction => ({ kind: "moveTo", folder: "" });

export function RuleEditor({ canMove = true, rule, folders, labels, onSave, onClose }: {
  /** Akun POP3 tidak punya folder untuk dituju. */
  canMove?: boolean;
  rule: Rule;
  folders: Folder[];
  labels: LabelDef[];
  onSave: (rule: Rule) => void;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState<Rule>({ ...rule, conditions: [...rule.conditions], actions: [...rule.actions] });
  const [error, setError] = useState("");

  const ubahKondisi = (index: number, kondisi: RuleCondition) =>
    setDraft((d) => ({ ...d, conditions: d.conditions.map((c, i) => (i === index ? kondisi : c)) }));

  const ubahAksi = (index: number, aksi: RuleAction) =>
    setDraft((d) => ({ ...d, actions: d.actions.map((a, i) => (i === index ? aksi : a)) }));

  function simpan() {
    const nama = draft.name.trim();
    if (!nama) { setError(t("Nama aturan harus diisi")); return; }
    if (draft.conditions.length === 0) { setError(t("Tambahkan minimal satu syarat")); return; }
    if (draft.actions.length === 0) { setError(t("Tambahkan minimal satu tindakan")); return; }
    const kosong = draft.conditions.some((c) => c.field !== "hasAttachment" && !c.value.trim());
    if (kosong) { setError(t("Semua syarat harus diisi")); return; }
    const folderKosong = draft.actions.some((a) => a.kind === "moveTo" && !a.folder);
    if (folderKosong) { setError(t("Pilih folder tujuan")); return; }
    setError("");
    onSave({ ...draft, name: nama });
  }

  return (
    <div className="overlay" onClick={onClose}>
      <div className="cal-dialog rule-editor" role="dialog" aria-modal="true" aria-label={t("Aturan")} onClick={(e) => e.stopPropagation()}>
        <h3>{rule.name ? t("Ubah aturan") : t("Aturan baru")}</h3>
        <div className="field">
          <label htmlFor="rule-name">{t("Nama aturan")}</label>
          <input id="rule-name" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
        </div>

        <div className="field">
          <label htmlFor="rule-match">{t("Cocokkan")}</label>
          <select id="rule-match" value={draft.matchAll ? "all" : "any"}
            onChange={(e) => setDraft({ ...draft, matchAll: e.target.value === "all" })}>
            <option value="all">{t("Semua syarat")}</option>
            <option value="any">{t("Salah satu syarat")}</option>
          </select>
        </div>

        <div className="rule-block">
          <div className="rule-block-head">{t("Syarat")}</div>
          {draft.conditions.map((kondisi, index) => (
            <div className="rule-row" key={`k-${index}`}>
              <select aria-label={t("Jenis syarat {v0}", { v0: index + 1 })} value={kondisi.field}
                onChange={(e) => {
                  const field = e.target.value;
                  if (field === "hasAttachment") { ubahKondisi(index, { field: "hasAttachment" }); return; }
                  const nilai = "value" in kondisi ? kondisi.value : "";
                  if (field === "sizeOver") { ubahKondisi(index, { field: "sizeOver", value: nilai }); return; }
                  ubahKondisi(index, { field: field as "from" | "to" | "subject", op: "contains", value: nilai });
                }}>
                {FIELDS.map((f) => <option key={f.value} value={f.value}>{t(f.text)}</option>)}
              </select>
              {kondisi.field !== "hasAttachment" && (
                <>
                  {kondisi.field !== "sizeOver" && (
                    <select aria-label={t("Operator syarat {v0}", { v0: index + 1 })} value={(kondisi as { op: string }).op}
                      onChange={(e) => ubahKondisi(index, {
                        field: kondisi.field as "from" | "to" | "subject",
                        op: e.target.value as "contains" | "is" | "startsWith" | "endsWith",
                        value: kondisi.value,
                      })}>
                      {OPS.map((o) => <option key={o.value} value={o.value}>{t(o.text)}</option>)}
                    </select>
                  )}
                  <input aria-label={t("Nilai syarat {v0}", { v0: index + 1 })} value={kondisi.value}
                    onChange={(e) => ubahKondisi(index, { ...kondisi, value: e.target.value })} />
                </>
              )}
              <button className="icon-btn" aria-label={t("Hapus syarat {v0}", { v0: index + 1 })}
                onClick={() => setDraft({ ...draft, conditions: draft.conditions.filter((_, i) => i !== index) })}>×</button>
            </div>
          ))}
          <button className="link" onClick={() => setDraft({ ...draft, conditions: [...draft.conditions, emptyCondition()] })}>{t("Tambah syarat")}</button>
        </div>

        <div className="rule-block">
          <div className="rule-block-head">{t("Tindakan")}</div>
          {draft.actions.map((aksi, index) => (
            <div className="rule-row" key={`a-${index}`}>
              <select aria-label={t("Jenis tindakan {v0}", { v0: index + 1 })} value={aksi.kind}
                onChange={(e) => {
                  const kind = e.target.value;
                  if (kind === "moveTo") { ubahAksi(index, { kind: "moveTo", folder: "" }); return; }
                  if (kind === "label") { ubahAksi(index, { kind: "label", slug: labels[0]?.id ?? "" }); return; }
                  if (kind === "markRead") { ubahAksi(index, { kind: "markRead" }); return; }
                  if (kind === "flag") { ubahAksi(index, { kind: "flag" }); return; }
                  ubahAksi(index, { kind: "discard" });
                }}>
                {ACTIONS.filter((a) => canMove || a.value !== "moveTo").map((a) => <option key={a.value} value={a.value}>{t(a.text)}</option>)}
              </select>
              {aksi.kind === "moveTo" && (
                <select aria-label={t("Folder tindakan {v0}", { v0: index + 1 })} value={aksi.folder}
                  onChange={(e) => ubahAksi(index, { kind: "moveTo", folder: e.target.value })}>
                  <option value="">{t("Pilih folder")}</option>
                  {folders.map((f) => <option key={f.id} value={f.name}>{f.name}</option>)}
                </select>
              )}
              {aksi.kind === "label" && (
                <select aria-label={t("Label tindakan {v0}", { v0: index + 1 })} value={aksi.slug}
                  onChange={(e) => ubahAksi(index, { kind: "label", slug: e.target.value })}>
                  {labels.map((l) => <option key={l.id} value={l.id}>{l.name}</option>)}
                </select>
              )}
              <button className="icon-btn" aria-label={t("Hapus tindakan {v0}", { v0: index + 1 })}
                onClick={() => setDraft({ ...draft, actions: draft.actions.filter((_, i) => i !== index) })}>×</button>
            </div>
          ))}
          <button className="link" onClick={() => setDraft({ ...draft, actions: [...draft.actions, canMove ? emptyAction() : { kind: "markRead" }] })}>{t("Tambah tindakan")}</button>
        </div>

        <label className="cal-check">
          <input type="checkbox" checked={draft.stop} aria-label={t("Berhenti memproses aturan lain")}
            onChange={(e) => setDraft({ ...draft, stop: e.target.checked })} />
          
          {t("Berhenti memproses aturan lain")}
        </label>

        {error && <p className="error" role="alert">{error}</p>}
        <div className="cal-dialog-foot">
          <button className="btn-dark" onClick={simpan}>{t("Simpan aturan")}</button>
          <button className="btn-line" onClick={onClose}>{t("Batal")}</button>
        </div>
      </div>
    </div>
  );
}
