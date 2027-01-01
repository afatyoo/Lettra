import type { MailtoDraft, Outgoing } from "../data/backend";
import type { Draft } from "./Composer";

const escapeHtml = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** Isi jendela tulis dari tautan mailto, dengan teks di-escape. */
export function draftFromMailto(draft: MailtoDraft) {
  return {
    to: draft.to,
    cc: draft.cc,
    bcc: draft.bcc,
    subject: draft.subject,
    html: escapeHtml(draft.body).replace(/\n/g, "<br>"),
  };
}

/** Isi jendela tulis dari email yang batal dikirim. */
export function draftFromOutgoing(m: Outgoing): Draft {
  const html = m.html.replace(/<img\b[^>]*\bsrc="cid:([^"]+)"[^>]*>/gi, (tag, cid: string) => {
    const image = m.attachments.find((a) => a.cid === cid && a.data);
    return image ? `<img data-cid="${cid}" src="data:${image.mime};base64,${image.data}">` : tag;
  });
  return {
    to: m.to, cc: m.cc, bcc: m.bcc, subject: m.subject, html, inReplyTo: m.inReplyTo,
    files: m.attachments.filter((a) => !a.cid),
    identityId: m.identityId, holdSeconds: m.holdSeconds, ...(m.sendAt ? { sendAt: m.sendAt } : {}), requestReceipt: m.requestReceipt, priority: m.priority, replyTo: m.replyTo, ...(m.protect ? { protect: m.protect } : {}),
  };
}
