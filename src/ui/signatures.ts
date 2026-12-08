// Kumpulan tanda tangan per akun, disimpan di setelan "signatures" sebagai JSON.
// Setelan lama "signature" (satu teks) tetap diisi dengan tanda tangan email baru,
// supaya versi lama dan kode yang belum tahu kumpulan ini tetap jalan.

export type Signature = { id: string; name: string; text: string };
export type SignatureLibrary = { list: Signature[]; newId: string | null; replyId: string | null };

export const SIGNATURES_KEY = "signatures";

export function parseLibrary(settings: Record<string, string>, defaultName: string): SignatureLibrary {
  try {
    const raw = settings[SIGNATURES_KEY];
    if (raw) {
      const v = JSON.parse(raw) as Partial<SignatureLibrary>;
      const list = Array.isArray(v.list)
        ? v.list.filter((s): s is Signature => !!s && typeof s.id === "string" && typeof s.text === "string").map((s) => ({ id: s.id, name: String(s.name ?? ""), text: s.text }))
        : [];
      const ada = (id: unknown) => (typeof id === "string" && list.some((s) => s.id === id) ? id : null);
      return { list, newId: ada(v.newId), replyId: ada(v.replyId) };
    }
  } catch {
    // Isi rusak: jatuh ke setelan lama di bawah.
  }
  const lama = (settings.signature ?? "").trim();
  if (!lama) return { list: [], newId: null, replyId: null };
  return { list: [{ id: "default", name: defaultName, text: lama }], newId: "default", replyId: "default" };
}

export function signatureText(lib: SignatureLibrary, kind: "new" | "reply"): string {
  const id = kind === "new" ? lib.newId : lib.replyId;
  return lib.list.find((s) => s.id === id)?.text ?? "";
}

export function newSignatureId(): string {
  return `sig-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}
