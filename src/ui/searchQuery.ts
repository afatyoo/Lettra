import { t } from "../i18n";
/** Sintaks pencarian sederhana: teks bebas + operator key:value. */

export type SearchFilter = {
  text: string;
  from?: string;
  to?: string;
  subject?: string;
  hasAttachment?: boolean;
  unread?: boolean;
  flagged?: boolean;
  before?: string;
  after?: string;
  folder?: string;
  label?: string;
  minSizeKb?: number;
};

const DATE = /^\d{4}-\d{2}-\d{2}$/;

/** Pecah masukan menjadi potongan, menghormati tanda kutip. */
function potong(input: string): string[] {
  const out: string[] = [];
  let current = "";
  let kutip = false;
  for (const c of input) {
    if (c === '"') { kutip = !kutip; continue; }
    if (/\s/.test(c) && !kutip) {
      if (current) { out.push(current); current = ""; }
      continue;
    }
    current += c;
  }
  if (current) out.push(current);
  return out;
}

export function parseSearch(input: string): SearchFilter {
  const filter: SearchFilter = { text: "" };
  const bebas: string[] = [];
  for (const bagian of potong(input)) {
    const cocok = /^(from|to|subject|has|is|before|after|in|label|larger):(.+)$/i.exec(bagian);
    if (!cocok) { bebas.push(bagian); continue; }
    const [, key, raw] = cocok;
    const value = raw.trim();
    switch (key.toLowerCase()) {
      case "from": filter.from = value; break;
      case "to": filter.to = value; break;
      case "subject": filter.subject = value; break;
      case "has":
        if (value.toLowerCase() === "attachment") filter.hasAttachment = true;
        else bebas.push(bagian);
        break;
      case "is":
        if (value.toLowerCase() === "unread") filter.unread = true;
        else if (value.toLowerCase() === "starred") filter.flagged = true;
        else bebas.push(bagian);
        break;
      case "before":
        if (DATE.test(value)) filter.before = value;
        else bebas.push(bagian);
        break;
      case "after":
        if (DATE.test(value)) filter.after = value;
        else bebas.push(bagian);
        break;
      case "in": filter.folder = value; break;
      case "label": filter.label = value; break;
      case "larger": {
        const mb = Number(value);
        if (Number.isFinite(mb) && mb > 0) filter.minSizeKb = Math.round(mb * 1024);
        else bebas.push(bagian);
        break;
      }
      default: bebas.push(bagian);
    }
  }
  filter.text = bebas.join(" ").trim();
  return filter;
}

const kutipBila = (value: string) => (/\s/.test(value) ? `"${value}"` : value);

export function formatSearch(filter: SearchFilter): string {
  const bagian: string[] = [];
  if (filter.text.trim()) bagian.push(filter.text.trim());
  if (filter.from) bagian.push(`from:${kutipBila(filter.from)}`);
  if (filter.to) bagian.push(`to:${kutipBila(filter.to)}`);
  if (filter.subject) bagian.push(`subject:${kutipBila(filter.subject)}`);
  if (filter.hasAttachment) bagian.push("has:attachment");
  if (filter.unread) bagian.push("is:unread");
  if (filter.flagged) bagian.push("is:starred");
  if (filter.after) bagian.push(`after:${filter.after}`);
  if (filter.before) bagian.push(`before:${filter.before}`);
  if (filter.folder) bagian.push(`in:${kutipBila(filter.folder)}`);
  if (filter.label) bagian.push(`label:${kutipBila(filter.label)}`);
  if (filter.minSizeKb) bagian.push(`larger:${filter.minSizeKb / 1024}`);
  return bagian.join(" ");
}

/** Ringkasan filter untuk chip di atas hasil. */
export function chips(filter: SearchFilter): { key: keyof SearchFilter; text: string }[] {
  const out: { key: keyof SearchFilter; text: string }[] = [];
  if (filter.text) out.push({ key: "text", text: filter.text });
  if (filter.from) out.push({ key: "from", text: t("Dari {v}", { v: filter.from }) });
  if (filter.to) out.push({ key: "to", text: t("Kepada {v}", { v: filter.to }) });
  if (filter.subject) out.push({ key: "subject", text: t("Subjek {v}", { v: filter.subject }) });
  if (filter.hasAttachment) out.push({ key: "hasAttachment", text: t("Ada lampiran") });
  if (filter.unread) out.push({ key: "unread", text: t("Belum dibaca") });
  if (filter.flagged) out.push({ key: "flagged", text: t("Berbintang") });
  if (filter.after) out.push({ key: "after", text: t("Setelah {v}", { v: filter.after }) });
  if (filter.before) out.push({ key: "before", text: t("Sebelum {v}", { v: filter.before }) });
  if (filter.folder) out.push({ key: "folder", text: t("Folder {v}", { v: filter.folder }) });
  if (filter.label) out.push({ key: "label", text: t("Label {v}", { v: filter.label }) });
  if (filter.minSizeKb) out.push({ key: "minSizeKb", text: t("Lebih dari {n} MB", { n: filter.minSizeKb / 1024 }) });
  return out;
}
