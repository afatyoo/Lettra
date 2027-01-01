import { useSyncExternalStore } from "react";
import { en } from "./locales/en";

/** Bahasa antarmuka. Kunci kamus adalah teks bahasa Indonesia aslinya. */
export type Lang = "id" | "en";

const KEY = "lettra.lang";
let current: Lang = read();
const listeners = new Set<() => void>();

function read(): Lang {
  try {
    const v = globalThis.localStorage?.getItem(KEY);
    if (v === "en" || v === "id") return v;
  } catch { /* penyimpanan tidak tersedia */ }
  // Belum pernah dipilih: ikuti bahasa sistem.
  return globalThis.navigator?.language?.toLowerCase().startsWith("id") ? "id" : "en";
}

export function getLang(): Lang {
  return current;
}

export function setLang(lang: Lang): void {
  current = lang;
  try { globalThis.localStorage?.setItem(KEY, lang); } catch { /* abaikan */ }
  document.documentElement.lang = lang;
  for (const l of listeners) l();
}

/** Locale untuk format tanggal dan angka. */
export function locale(): string {
  return current === "en" ? "en-GB" : "id-ID";
}

/** Terjemahkan teks. `{nama}` di dalam teks diganti dari `vars`. Teks tanpa terjemahan tampil apa adanya. */
export function t(text: string, vars?: Record<string, string | number>): string {
  // Bahasa Inggris membedakan satu dan banyak: kunci berakhiran "|1" dipakai bila angkanya 1.
  const one = current === "en" && vars && Object.values(vars).includes(1) ? en[`${text}|1`] : undefined;
  let out = current === "en" ? (one ?? en[text] ?? text) : text;
  if (vars) out = out.replace(/\{(\w+)\}/g, (m: string, k: string) => (k in vars ? String(vars[k]) : m));
  return out;
}

/** Hook supaya komponen digambar ulang saat bahasa diganti. */
export function useLang(): Lang {
  return useSyncExternalStore(
    (cb) => { listeners.add(cb); return () => listeners.delete(cb); },
    () => current,
  );
}
