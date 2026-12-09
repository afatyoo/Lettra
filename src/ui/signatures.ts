import DOMPurify from "dompurify";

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

const ALLOWED_TAGS = ["b", "strong", "i", "em", "u", "s", "br", "p", "div", "span", "a", "img", "hr", "font", "ul", "ol", "li", "table", "tbody", "tr", "td", "small", "big", "sub", "sup", "blockquote", "h1", "h2", "h3", "h4"];
const ALLOWED_ATTR = ["href", "src", "alt", "width", "height", "style", "color", "data-cid", "title", "align", "colspan", "rowspan"];
const SAFE_HREF = /^(https?:|mailto:|tel:)/i;
const SAFE_SRC = /^(data:image\/(png|jpeg|gif|webp);base64,|https:)/i;
const BAD_STYLE = /expression|url\s*\(|javascript:|@import/i;

// Instance sendiri supaya hook di bawah tidak ikut berlaku di pemakaian DOMPurify lain.
let purifier: ReturnType<typeof DOMPurify> | null = null;
function getPurifier() {
  if (purifier) return purifier;
  const p = DOMPurify(window);
  p.addHook("uponSanitizeAttribute", (_node, data) => {
    const value = data.attrValue.trim();
    if (data.attrName === "href" && !SAFE_HREF.test(value)) data.keepAttr = false;
    if (data.attrName === "src" && !SAFE_SRC.test(value)) data.keepAttr = false;
    if (data.attrName === "style" && BAD_STYLE.test(value)) data.keepAttr = false;
  });
  purifier = p;
  return p;
}

/**
 * Bersihkan HTML tanda tangan dengan DOMPurify: hanya tag dan atribut tata letak sederhana,
 * tanpa skrip, event handler, atau URL berbahaya. Gambar hanya data:image (logo) atau https.
 * Tag lain dibuka (isinya tetap), kecuali tag berbahaya yang dibuang beserta isinya.
 */
export function sanitizeSignatureHtml(html: string): string {
  return getPurifier().sanitize(html, {
    ALLOWED_TAGS,
    ALLOWED_ATTR,
    ALLOW_DATA_ATTR: false,
    ALLOW_UNKNOWN_PROTOCOLS: false,
    ADD_DATA_URI_TAGS: ["img"],
    KEEP_CONTENT: true,
  });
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
