import type { Email } from "../data/backend";
import type { NoteInput, TaskInput } from "../data/pim";
import { t } from "../i18n";
import { escapeHtml } from "./Composer";
import { longTime } from "./format";

/** Batas teks email yang disalin ke catatan. */
export const NOTE_TEXT_MAX = 20000;

/** "Dari: Nama <alamat>, tanggal". */
export function fromLine(m: Email): string {
  const who = m.fromName && m.fromName !== m.fromEmail ? `${m.fromName} <${m.fromEmail}>` : m.fromEmail;
  return `${t("Dari:")} ${who}, ${longTime(m.receivedAt)}`;
}

/** Tugas baru dari email: judul = subjek, catatan = pengirim dan tanggal, tautan = Message-ID. */
export function taskFromEmail(m: Email, messageId: string): TaskInput {
  const id = messageId.trim().replace(/^<|>$/g, "");
  return { uid: "", title: m.subject.trim() || t("(tanpa subjek)"), notes: fromLine(m), emailId: id || null };
}

/** Catatan baru dari email: subjek di baris pertama, pengirim dan tanggal, lalu teks emailnya. */
export function noteFromEmail(m: Email, text: string): NoteInput {
  const line = (s: string) => (s.trim() ? `<div>${escapeHtml(s)}</div>` : "<div><br></div>");
  let body = text.replace(/\r\n?/g, "\n").trim();
  if (body.length > NOTE_TEXT_MAX) body = `${body.slice(0, NOTE_TEXT_MAX).trimEnd()}…`;
  // Baris kosong beruntun diringkas jadi satu.
  const lines = body ? body.replace(/\n{3,}/g, "\n\n").split("\n") : [];
  const html = [line(m.subject.trim() || t("(tanpa subjek)")), line(fromLine(m)), "<div><br></div>", ...lines.map(line)].join("");
  return { uid: null, html, labels: [], pinned: false, files: [] };
}
