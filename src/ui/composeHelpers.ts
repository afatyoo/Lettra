/** Pembantu murni untuk jendela tulis. */

const KATA_LAMPIRAN = [
  "lampiran", "terlampir", "dilampirkan", "lampirkan",
  "attached", "attachment", "attaching", "enclosed",
];

/** Buang bagian kutipan supaya kata "terlampir" di email lama tidak dihitung. */
function tanpaKutipan(text: string): string {
  const blok = text.split(/<blockquote[\s>]/i)[0];
  const baris = blok.split(/\r?\n/);
  const mulai = baris.findIndex((line) => /^(Pada .+ menulis|On .+ wrote):/.test(line.trim()));
  return (mulai === -1 ? baris : baris.slice(0, mulai)).join("\n");
}

export function mentionsAttachment(text: string): boolean {
  const bersih = tanpaKutipan(text).toLowerCase();
  return KATA_LAMPIRAN.some((kata) => new RegExp(`\\b${kata}\\b`, "i").test(bersih));
}

export type InlineImage = { cid: string; mime: string; data: string };

/** Ubah gambar tempel (data URL) menjadi lampiran inline dengan cid. */
export function extractCidImages(html: string): { html: string; images: InlineImage[] } {
  const images: InlineImage[] = [];
  const hasil = html.replace(/<img\b[^>]*>/gi, (tag) => {
    const cid = /data-cid="([^"]+)"/i.exec(tag)?.[1];
    const src = /src="([^"]*)"/i.exec(tag)?.[1] ?? "";
    if (!cid) return tag;
    const mime = /^data:(image\/(png|jpeg|gif|webp));base64,/i.exec(src)?.[1]?.toLowerCase();
    const data = mime ? src.slice(src.indexOf(",") + 1) : "";
    if (!mime || !data) return "";
    images.push({ cid, mime, data });
    return `<img src="cid:${cid}">`;
  });
  return { html: hasil, images };
}

export function fileSizeLabel(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1048576).toFixed(1)} MB`;
}

/** Isi berkas dalam base64. */
export function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).split(",")[1] ?? "");
    r.onerror = () => reject(r.error);
    r.readAsDataURL(file);
  });
}

/** Alamat tautan dari ketikan pengguna: domain diberi https, alamat email diberi mailto. Skema lain ditolak. */
export function linkUrl(text: string): string | null {
  const s = text.trim();
  if (/^(https?:\/\/|mailto:)\S+$/i.test(s)) return s;
  const domain = String.raw`(?:[\p{L}\p{N}](?:[\p{L}\p{N}-]*[\p{L}\p{N}])?\.)+(?:xn--[a-z0-9-]+|\p{L}{2,})`;
  if (new RegExp(`^[^\\s@:/?#<>"]+@${domain}$`, "iu").test(s)) return `mailto:${s}`;
  if (new RegExp(`^${domain}(?::\\d+)?(?:[/?#]\\S*)?$`, "iu").test(s)) return `https://${s}`;
  return null;
}
