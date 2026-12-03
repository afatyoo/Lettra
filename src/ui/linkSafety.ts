import { t } from "../i18n";
/** Penilaian sederhana untuk tautan mencurigakan di email. */

export type LinkVerdict = { level: "ok" | "warn"; reasons: string[] };

function host(url: string): string {
  try {
    return new URL(url).hostname.toLowerCase().replace(/^www\./, "");
  } catch {
    return "";
  }
}

const URL_TEXT = /^(https?:\/\/)?[\w.-]+\.[a-z]{2,}(\/\S*)?$/i;

export function assessLink(text: string, href: string): LinkVerdict {
  const reasons: string[] = [];
  let parsed: URL | null = null;
  try {
    parsed = new URL(href);
  } catch {
    return { level: "warn", reasons: [t("Alamat tautan tidak valid")] };
  }
  const tujuan = host(href);
  if (parsed.protocol === "http:") reasons.push(t("Tautan tidak memakai HTTPS"));
  if (/^[\d.]+$/.test(tujuan) || tujuan.startsWith("[")) reasons.push(t("Tautan menuju alamat IP"));
  if (tujuan.includes("xn--")) reasons.push(t("Nama domain memakai punycode"));
  if (parsed.username || parsed.password) reasons.push(t("Alamat menyembunyikan bagian sebelum @"));

  const teks = text.trim();
  if (teks && URL_TEXT.test(teks)) {
    const tampil = host(teks.startsWith("http") ? teks : `https://${teks}`);
    if (tampil && tampil !== tujuan) reasons.push(t("Teks tautan berbeda dengan alamat tujuan"));
  }
  return { level: reasons.length ? "warn" : "ok", reasons };
}
