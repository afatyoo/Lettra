import type { Backend } from "../data/backend";
import { t } from "../i18n";
import { sanitizeSignatureHtml } from "./signatures";

// Template balasan per akun, disimpan di setelan "templates" sebagai JSON seperti tanda tangan.

export type Template = { id: string; name: string; html: string };
export const TEMPLATES_KEY = "templates";
/** Sama dengan batas di sisi Rust (commands.rs). */
export const TEMPLATES_MAX = 1_000_000;

export const newTemplateId = () => `tpl-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;

export function parseTemplates(settings: Record<string, string>): Template[] {
  try {
    const v = JSON.parse(settings[TEMPLATES_KEY] || "[]") as unknown;
    if (!Array.isArray(v)) return [];
    return v.filter((x): x is Template => !!x && typeof x.id === "string" && typeof x.html === "string")
      .map((x) => ({ id: x.id, name: String(x.name ?? ""), html: sanitizeSignatureHtml(x.html) }));
  } catch {
    return [];
  }
}

/** Bersihkan, periksa, lalu simpan semua template akun ini. Mengembalikan daftar yang tersimpan. */
export async function saveTemplates(backend: Backend, list: Template[]): Promise<Template[]> {
  const names = new Set<string>();
  const clean = list.map((x) => {
    const name = x.name.trim();
    if (!name) throw t("Beri nama template dulu.");
    if (names.has(name.toLowerCase())) throw t("Nama template {name} sudah dipakai.", { name });
    names.add(name.toLowerCase());
    return { id: x.id, name, html: sanitizeSignatureHtml(x.html) };
  });
  const value = clean.length ? JSON.stringify(clean) : "";
  // Rust menghitung karakter Unicode, jadi panjang JavaScript tidak pernah lebih kecil.
  if (value.length > TEMPLATES_MAX) throw t("Template terlalu besar. Kurangi gambar di dalamnya.");
  await backend.setSetting(TEMPLATES_KEY, value);
  return clean;
}

/** Awal kutipan email yang dibalas: baris "Pada ..., ... menulis:" atau blok kutipannya. */
export function quoteStart(editor: HTMLElement): Element | null {
  const marked = editor.querySelector("[data-quote]");
  if (marked) return marked;
  const quote = editor.querySelector("blockquote");
  const intro = quote?.previousElementSibling;
  return intro && /(menulis|wrote):\s*$/.test(intro.textContent ?? "") ? intro : quote;
}

const isBlank = (html: string) => {
  const el = document.createElement("div");
  el.innerHTML = html;
  return !el.textContent?.trim() && !el.querySelector("img, hr");
};

/** Isi yang ditulis pengguna, tanpa tanda tangan dan kutipan. Kosong bila tidak ada tulisan. */
export function templateBody(editor: HTMLElement): string {
  const copy = editor.cloneNode(true) as HTMLElement;
  copy.querySelectorAll("[data-signature]").forEach((x) => x.remove());
  const start = quoteStart(copy);
  const quote = start?.matches("blockquote") ? null : start?.nextElementSibling;
  if (quote?.matches("blockquote")) quote.remove();
  start?.remove();
  const blank = (n: Node | null) => !!n && (n instanceof HTMLElement ? isBlank(n.outerHTML) : !n.textContent?.trim());
  while (blank(copy.firstChild)) copy.firstChild!.remove();
  while (blank(copy.lastChild)) copy.lastChild!.remove();
  return sanitizeSignatureHtml(copy.innerHTML);
}

/**
 * Sisipkan template di kursor. Tanpa kursor, atau bila kursor ada di tanda tangan atau kutipan,
 * template masuk di atas tanda tangan dan kutipan.
 */
export function insertTemplate(editor: HTMLElement, html: string, cursor: Range | null) {
  const box = document.createElement("template");
  box.innerHTML = sanitizeSignatureHtml(html);
  // Gambar yang disisipkan dua kali tidak boleh berbagi Content-ID.
  box.content.querySelectorAll("img[data-cid]").forEach((img, i) => img.setAttribute("data-cid", `${newTemplateId()}-${i}`));
  const last = box.content.lastChild;
  if (!last) return;
  const marks = [editor.querySelector("[data-signature]"), quoteStart(editor)].filter((x): x is Element => !!x);
  const range = document.createRange();
  const usable = cursor && editor.contains(cursor.endContainer)
    && !(cursor.endContainer instanceof Element ? cursor.endContainer : cursor.endContainer.parentElement)?.closest("[data-signature], [data-quote], blockquote");
  if (usable) {
    range.setStart(cursor.endContainer, cursor.endOffset);
  } else {
    const first = marks.sort((a, b) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1))[0];
    range.selectNodeContents(editor);
    if (first) range.setEndBefore(first);
    const before = document.createElement("div");
    before.append(range.cloneContents());
    // Baris kosong pembuka tetap di bawah template, sebagai jarak ke tanda tangan.
    range.collapse(isBlank(before.innerHTML));
  }
  range.insertNode(box.content);
  range.setStartAfter(last);
  range.collapse(true);
  const sel = window.getSelection();
  sel?.removeAllRanges();
  sel?.addRange(range);
}
