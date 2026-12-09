// Kumpulan tanda tangan per akun, disimpan di setelan "signatures" sebagai JSON.
// Setelan lama "signature" (satu teks) tetap diisi dengan tanda tangan email baru,
// supaya versi lama dan kode yang belum tahu kumpulan ini tetap jalan.

/** html kosong berarti tanda tangan teks biasa (text). */
export type Signature = { id: string; name: string; text: string; html?: string };
export type SignatureUse = { newId: string | null; replyId: string | null };
export type SignatureLibrary = SignatureUse & {
  list: Signature[];
  /** Pilihan khusus per identitas. Identitas yang tidak ada di sini memakai newId/replyId umum. */
  byIdentity?: Record<string, SignatureUse>;
};

export const SIGNATURES_KEY = "signatures";
export const EMPTY_LIBRARY: SignatureLibrary = { list: [], newId: null, replyId: null };

export function parseLibrary(settings: Record<string, string>, defaultName: string): SignatureLibrary {
  try {
    const raw = settings[SIGNATURES_KEY];
    if (raw) {
      const v = JSON.parse(raw) as Partial<SignatureLibrary>;
      const list = Array.isArray(v.list)
        ? v.list
            .filter((s): s is Signature => !!s && typeof s.id === "string" && typeof s.text === "string")
            .map((s) => ({ id: s.id, name: String(s.name ?? ""), text: s.text, ...(typeof s.html === "string" && s.html ? { html: s.html } : {}) }))
        : [];
      const ada = (id: unknown) => (typeof id === "string" && list.some((s) => s.id === id) ? id : null);
      const byIdentity: Record<string, SignatureUse> = {};
      if (v.byIdentity && typeof v.byIdentity === "object") {
        for (const [key, use] of Object.entries(v.byIdentity)) {
          if (use && typeof use === "object") byIdentity[key] = { newId: ada(use.newId), replyId: ada(use.replyId) };
        }
      }
      return { list, newId: ada(v.newId), replyId: ada(v.replyId), ...(Object.keys(byIdentity).length ? { byIdentity } : {}) };
    }
  } catch {
    // Isi rusak: jatuh ke setelan lama di bawah.
  }
  const lama = (settings.signature ?? "").trim();
  if (!lama) return { ...EMPTY_LIBRARY };
  return { list: [{ id: "default", name: defaultName, text: lama }], newId: "default", replyId: "default" };
}

/** Tanda tangan yang dipakai untuk jenis email ini, mengikuti identitas pengirim bila diatur khusus. */
export function signatureFor(lib: SignatureLibrary, kind: "new" | "reply", identityId?: string | null): Signature | null {
  const use = (identityId && lib.byIdentity?.[identityId]) || lib;
  const id = kind === "new" ? use.newId : use.replyId;
  return lib.list.find((s) => s.id === id) ?? null;
}

export function signatureText(lib: SignatureLibrary, kind: "new" | "reply", identityId?: string | null): string {
  return signatureFor(lib, kind, identityId)?.text ?? "";
}

export function newSignatureId(): string {
  return `sig-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}

function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

const ALLOWED = new Set(["B", "STRONG", "I", "EM", "U", "S", "BR", "P", "DIV", "SPAN", "A", "IMG", "HR", "FONT", "UL", "OL", "LI", "TABLE", "TBODY", "TR", "TD", "SMALL", "BIG", "SUB", "SUP", "BLOCKQUOTE", "H1", "H2", "H3", "H4"]);
const DENY = new Set(["SCRIPT", "STYLE", "IFRAME", "OBJECT", "EMBED", "LINK", "META", "FORM", "INPUT", "BUTTON", "TEXTAREA", "SELECT", "TEMPLATE", "NOSCRIPT", "BASE", "FRAME", "FRAMESET"]);
const ATTRS = new Set(["href", "src", "alt", "width", "height", "style", "color", "data-cid", "title", "align", "colspan", "rowspan"]);

/**
 * Bersihkan HTML tanda tangan: hanya tag dan atribut tata letak sederhana, tanpa skrip,
 * event handler, atau URL berbahaya. Gambar hanya data:image (logo yang ditempel) atau https.
 */
export function sanitizeSignatureHtml(html: string): string {
  const doc = new DOMParser().parseFromString(`<div>${html}</div>`, "text/html");
  const root = doc.body.firstElementChild as HTMLElement | null;
  if (!root) return "";
  const walk = (el: Element) => {
    for (const child of [...el.children]) {
      const tag = child.tagName.toUpperCase();
      if (!ALLOWED.has(tag)) {
        if (DENY.has(tag) || child.namespaceURI !== "http://www.w3.org/1999/xhtml") { child.remove(); continue; }
        // Bersihkan isinya dulu, baru buka pembungkusnya; kalau dibalik, anak yang
        // naik ke atas tidak pernah ikut diperiksa.
        walk(child);
        child.replaceWith(...child.childNodes);
        continue;
      }
      for (const attr of [...child.attributes]) {
        const name = attr.name.toLowerCase();
        const value = attr.value.trim();
        if (name.startsWith("on") || !ATTRS.has(name)) { child.removeAttribute(attr.name); continue; }
        if (name === "href" && !/^(https?:|mailto:|tel:)/i.test(value)) child.removeAttribute(attr.name);
        if (name === "src" && !/^(data:image\/(png|jpeg|gif|webp);base64,|https:)/i.test(value)) child.removeAttribute(attr.name);
        if (name === "style" && /expression|url\s*\(|javascript:|@import/i.test(value)) child.removeAttribute(attr.name);
      }
      walk(child);
    }
  };
  walk(root);
  return root.innerHTML;
}

/** Isi blok tanda tangan (tanpa pembungkus) untuk disisipkan ke editor email. */
export function signatureBody(sig: Signature | null): string {
  if (!sig) return "";
  if (sig.html && sig.html.trim()) return sanitizeSignatureHtml(sig.html);
  const text = sig.text.trim();
  return text ? escapeHtml(text).replace(/\n/g, "<br>") : "";
}

/** Blok lengkap yang dipakai composer; kosong bila tidak ada tanda tangan. */
export function signatureBlock(sig: Signature | null): string {
  const body = signatureBody(sig);
  return body ? `<div data-signature>--<br>${body}</div>` : "";
}
