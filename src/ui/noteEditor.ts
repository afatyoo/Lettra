import DOMPurify from "dompurify";
import type { NoteFile } from "../data/pim";

// Pembantu editor catatan: sanitasi, gambar cid, daftar centang, dan teks pratinjau.

/** Batas gabungan lampiran dan gambar dalam satu catatan. */
export const NOTE_MAX_BYTES = 25 * 1024 * 1024;

const ALLOWED_TAGS = ["b", "strong", "i", "em", "u", "s", "strike", "del", "br", "p", "div", "span", "a", "img", "hr", "ul", "ol", "li", "blockquote", "pre", "code", "sub", "sup", "h1", "h2", "h3", "h4", "h5", "h6", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "caption", "colgroup", "col", "dl", "dt", "dd", "figure", "figcaption", "small", "mark", "q", "cite", "abbr", "kbd", "samp", "ins", "tt", "var"];
// Selalu bagian dari yang diizinkan ammonia di notes.rs, tidak pernah lebih.
const ALLOWED_ATTR = ["href", "alt", "title", "width", "height", "class", "data-cid", "data-checked", "colspan", "rowspan"];
const SAFE_HREF = /^(https?:|mailto:|tel:)/i;
const INLINE_IMAGE = /^data:(image\/(?:png|jpeg|gif|webp));base64,([a-z0-9+/=\s]+)$/i;
const BLOCKS = new Set(["P", "DIV", "UL", "OL", "LI", "BLOCKQUOTE", "PRE", "H1", "H2", "H3", "H4", "H5", "H6", "TABLE", "THEAD", "TBODY", "TR", "HR"]);

// Instance sendiri supaya hook ini tidak ikut berlaku di pemakaian DOMPurify lain.
let purifier: ReturnType<typeof DOMPurify> | null = null;
function getPurifier() {
  if (purifier) return purifier;
  const p = DOMPurify(window);
  p.addHook("uponSanitizeAttribute", (node, data) => {
    const value = data.attrValue.trim();
    if (data.attrName === "href" && !SAFE_HREF.test(value)) data.keepAttr = false;
    if (data.attrName === "class") {
      if (node.nodeName === "UL" && value.split(/\s+/).includes("checklist")) data.attrValue = "checklist";
      else data.keepAttr = false;
    }
    if (data.attrName === "data-cid" && node.nodeName !== "IMG") data.keepAttr = false;
    if (data.attrName === "data-checked" && node.nodeName !== "LI") data.keepAttr = false;
  });
  purifier = p;
  return p;
}

/** Dokumen mati: skrip tidak jalan dan gambar tidak diunduh. */
const parse = (html: string) => new DOMParser().parseFromString(html, "text/html").body;

/**
 * Bersihkan HTML catatan. Semua src dibuang: gambar hanya dikenali lewat data-cid,
 * jadi tidak ada gambar dari internet dan hasilnya tidak pernah memuat data URL.
 */
export function sanitizeNoteHtml(html: string): string {
  const clean = getPurifier().sanitize(html, { ALLOWED_TAGS, ALLOWED_ATTR, ALLOW_DATA_ATTR: false, ALLOW_ARIA_ATTR: false, ALLOW_UNKNOWN_PROTOCOLS: false, KEEP_CONTENT: true });
  const body = parse(clean);
  body.querySelectorAll("img:not([data-cid]), img[data-cid='']").forEach((i) => i.remove());
  tidyChecklists(body);
  return body.innerHTML;
}

/** Samakan atribut daftar centang; butir di luar daftar centang tidak boleh punya tanda. */
export function tidyChecklists(root: HTMLElement): void {
  root.querySelectorAll("li").forEach((li) => {
    if (li.parentElement?.matches("ul.checklist")) {
      const v = li.getAttribute("data-checked") === "true" ? "true" : "false";
      if (li.getAttribute("data-checked") !== v) li.setAttribute("data-checked", v);
    } else li.removeAttribute("data-checked");
  });
}

/** Peran untuk pembaca layar, hanya di editor. Dibuang lagi saat disimpan. */
export function decorateChecklists(root: HTMLElement): void {
  tidyChecklists(root);
  root.querySelectorAll("li[role]:not([data-checked])").forEach((li) => { li.removeAttribute("role"); li.removeAttribute("aria-checked"); });
  root.querySelectorAll("ul[role]:not(.checklist)").forEach((ul) => ul.removeAttribute("role"));
  root.querySelectorAll("ul.checklist").forEach((ul) => ul.setAttribute("role", "group"));
  root.querySelectorAll("ul.checklist > li").forEach((li) => {
    li.setAttribute("role", "checkbox");
    li.setAttribute("aria-checked", li.getAttribute("data-checked")!);
  });
}

/** Cid gambar yang dipakai di html. */
export function usedCids(html: string): Set<string> {
  return new Set([...parse(html).querySelectorAll("img[data-cid]")].map((i) => i.getAttribute("data-cid")!));
}

export const newCid = () => `note-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;

export function base64Size(data: string): number {
  const s = data.replace(/\s/g, "");
  return Math.max(0, Math.floor((s.length * 3) / 4) - (s.endsWith("==") ? 2 : s.endsWith("=") ? 1 : 0));
}

/** HTML untuk ditampilkan di editor: sudah bersih, gambar cid diisi dari data berkasnya. */
export function htmlToEditor(html: string, images: Map<string, NoteFile>): string {
  const body = parse(sanitizeNoteHtml(html));
  wrapLooseText(body);
  body.querySelectorAll<HTMLImageElement>("img").forEach((img) => {
    const f = images.get(img.getAttribute("data-cid")!);
    if (f?.data && /^image\/[\w.+-]+$/i.test(f.mime)) img.setAttribute("src", `data:${f.mime};base64,${f.data}`);
  });
  return body.innerHTML;
}

/** HTML yang disimpan: tanpa src, gaya, atau peran tambahan dari editor. */
export function editorToHtml(root: HTMLElement): string {
  const copy = root.cloneNode(true) as HTMLElement;
  copy.querySelectorAll("img").forEach((i) => i.removeAttribute("src"));
  return sanitizeNoteHtml(copy.innerHTML);
}

/** Tempelan: gambar data URL menjadi berkas cid, gambar lain yang tidak dikenal dibuang. */
export function cleanPaste(html: string, known: Set<string>): { html: string; files: NoteFile[] } {
  const body = parse(html);
  const files: NoteFile[] = [];
  body.querySelectorAll("img").forEach((img) => {
    if (known.has(img.getAttribute("data-cid") ?? "")) return;
    const m = INLINE_IMAGE.exec(img.getAttribute("src") ?? "");
    if (!m) { img.remove(); return; }
    const data = m[2].replace(/\s/g, "");
    const mime = m[1].toLowerCase();
    const cid = newCid();
    files.push({ name: `gambar-${files.length + 1}.${mime === "image/jpeg" ? "jpg" : mime.split("/")[1]}`, mime, size: base64Size(data), cid, data });
    img.setAttribute("data-cid", cid);
  });
  return { html: sanitizeNoteHtml(body.innerHTML), files };
}

/** Teks polos per baris, untuk judul, pratinjau, dan pencarian. */
export function htmlToText(html: string): string {
  let out = "";
  const line = () => { if (out && !out.endsWith("\n")) out += "\n"; };
  const walk = (node: Node) => {
    if (node.nodeType === Node.TEXT_NODE) { out += (node.textContent ?? "").replace(/[\s\u200b]+/g, " "); return; }
    if (node.nodeName === "BR") { out += "\n"; return; }
    const block = BLOCKS.has(node.nodeName);
    if (block) line();
    node.childNodes.forEach(walk);
    if (block) line();
    if (node.nodeName === "TD" || node.nodeName === "TH") out += " ";
  };
  walk(parse(sanitizeNoteHtml(html)));
  return out.split("\n").map((l) => l.trim()).join("\n").replace(/\n{3,}/g, "\n\n").trim();
}

/** Baris pratinjau: isi setelah judul. */
export function previewLine(text: string, title: string): string {
  const lines = text.split("\n").map((l) => l.trim()).filter(Boolean);
  if (title && lines[0]?.startsWith(title.trim())) lines.shift();
  return lines.join(" ").slice(0, 200);
}

export function isEmptyHtml(html: string): boolean {
  return !/<img\b/i.test(html) && htmlToText(html) === "";
}

/** Teks lepas di tingkat teratas dibungkus div, supaya baris pertama selalu satu blok. */
export function wrapLooseText(root: HTMLElement): void {
  let box: HTMLElement | null = null;
  for (const node of [...root.childNodes]) {
    if (BLOCKS.has(node.nodeName)) { box = null; continue; }
    if (!box) {
      if (node.nodeType === Node.TEXT_NODE && !node.textContent?.trim()) { node.remove(); continue; }
      box = root.ownerDocument.createElement("div");
      root.insertBefore(box, node);
    }
    box.appendChild(node);
    if (node.nodeName === "BR") box = null;
  }
}

const emptyItem = (el: Element) => !el.querySelector("img") && (el.textContent ?? "").replace(/\u200b/g, "").trim() === "";

/** Butir centang tempat node berada, kalau ada. */
export function checklistItem(root: HTMLElement, node: Node | null): HTMLLIElement | null {
  const el = node instanceof Element ? node : node?.parentElement;
  const li = el?.closest<HTMLLIElement>("li") ?? null;
  return li && root.contains(li) && li.parentElement?.matches("ul.checklist") ? li : null;
}

export function toggleItem(li: HTMLElement): boolean {
  const on = li.getAttribute("data-checked") !== "true";
  li.setAttribute("data-checked", String(on));
  if (li.hasAttribute("aria-checked")) li.setAttribute("aria-checked", String(on));
  return on;
}

function caret(node: Node, offset = 0): void {
  const r = document.createRange();
  r.setStart(node, offset);
  r.collapse(true);
  const s = window.getSelection();
  s?.removeAllRanges();
  s?.addRange(r);
}

const blankLine = () => {
  const d = document.createElement("div");
  d.appendChild(document.createElement("br"));
  return d;
};

/** Editor yang dikosongkan tetap punya satu baris, supaya ketikan masuk ke dalam blok. */
export function ensureLine(root: HTMLElement): void {
  if (root.childNodes.length && !(root.childNodes.length === 1 && root.firstChild!.nodeName === "BR")) return;
  const line = blankLine();
  root.replaceChildren(line);
  if (document.activeElement === root) caret(line);
}

/** Enter di daftar centang: butir baru, atau keluar dari daftar kalau butirnya kosong. */
export function checklistEnter(root: HTMLElement, range: Range): boolean {
  const li = checklistItem(root, range.startContainer);
  if (!li) return false;
  if (!range.collapsed) {
    // Pilihan yang melewati beberapa butir dibiarkan ke perilaku bawaan.
    if (checklistItem(root, range.endContainer) !== li) return false;
    range.deleteContents();
  }
  const list = li.parentElement!;
  if (emptyItem(li)) {
    const line = blankLine();
    const rest = [...list.children].slice([...list.children].indexOf(li) + 1);
    list.after(line);
    if (rest.length) {
      const tail = list.cloneNode(false) as HTMLElement;
      tail.append(...rest);
      line.after(tail);
    }
    li.remove();
    if (!list.children.length) list.remove();
    caret(line);
    return true;
  }
  const tail = document.createRange();
  tail.setStart(range.startContainer, range.startOffset);
  tail.setEnd(li, li.childNodes.length);
  const next = document.createElement("li");
  next.append(tail.extractContents());
  next.setAttribute("data-checked", "false");
  for (const item of [li, next]) if (emptyItem(item)) item.replaceChildren(document.createElement("br"));
  li.after(next);
  caret(next);
  return true;
}

/** Ubah daftar centang menjadi daftar titik biasa. */
export function checklistToBullets(list: HTMLElement): void {
  list.removeAttribute("class");
  list.removeAttribute("role");
  for (const li of list.children) for (const a of ["data-checked", "role", "aria-checked"]) li.removeAttribute(a);
}

/** Nyalakan atau matikan daftar centang pada baris yang dipilih. */
export function toggleChecklist(root: HTMLElement, range: Range): void {
  const { startContainer, startOffset } = range;
  const el = startContainer instanceof Element ? startContainer : startContainer.parentElement;
  const list = el?.closest<HTMLElement>("ul, ol");
  let last: HTMLElement | null = null;
  if (list && list !== root && root.contains(list)) {
    if (list.matches("ul.checklist")) {
      const lines = [...list.children].map((li) => {
        const d = document.createElement("div");
        d.append(...li.childNodes);
        return d;
      });
      list.replaceWith(...lines);
      last = lines[0] ?? null;
    } else {
      const ul = document.createElement("ul");
      ul.className = "checklist";
      ul.append(...list.childNodes);
      list.replaceWith(ul);
      last = ul.querySelector("li");
    }
  } else {
    const at = startContainer === root ? root.childNodes[Math.min(startOffset, root.childNodes.length - 1)] : null;
    wrapLooseText(root);
    ensureLine(root);
    let blocks = [...root.children].filter((c) => !["UL", "OL", "TABLE", "HR"].includes(c.nodeName) && (at ? c.contains(at) || range.intersectsNode(c) : range.intersectsNode(c)));
    if (range.collapsed) blocks = blocks.filter((b) => b.contains(at ?? startContainer)).slice(0, 1);
    if (!blocks.length) {
      const line = blankLine();
      root.append(line);
      blocks = [line];
    }
    let ul: HTMLElement | null = null;
    for (const b of blocks) {
      // Blok yang tidak berurutan (terpisah tabel atau daftar lain) mendapat daftar sendiri.
      if (!ul || ul.nextElementSibling !== b) {
        ul = document.createElement("ul");
        ul.className = "checklist";
        b.before(ul);
      }
      const li = document.createElement("li");
      li.append(...b.childNodes);
      if (!li.childNodes.length) li.append(document.createElement("br"));
      b.remove();
      ul.append(li);
      last ??= li;
    }
  }
  decorateChecklists(root);
  if (startContainer !== root && root.contains(startContainer)) caret(startContainer, Math.min(startOffset, startContainer.nodeType === Node.TEXT_NODE ? startContainer.textContent!.length : startContainer.childNodes.length));
  else if (last) caret(last);
}

/** Sisipkan HTML yang sudah bersih di posisi kursor. */
export function insertCleanHtml(root: HTMLElement, html: string): void {
  if (document.execCommand?.("insertHTML", false, html)) return;
  const s = window.getSelection();
  const r = s?.rangeCount && root.contains(s.anchorNode) ? s.getRangeAt(0) : null;
  const t = document.createElement("template");
  t.innerHTML = html;
  if (!r) { root.append(t.content); return; }
  r.deleteContents();
  r.insertNode(t.content);
  r.collapse(false);
}
