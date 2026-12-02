import type { MailtoDraft } from "../data/backend";

const escapeHtml = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** Isi jendela tulis dari tautan mailto, dengan teks di-escape. */
export function draftFromMailto(draft: MailtoDraft) {
  return {
    to: draft.to,
    cc: draft.cc,
    subject: draft.subject,
    html: escapeHtml(draft.body).replace(/\n/g, "<br>"),
  };
}
