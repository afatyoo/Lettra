import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { getLang, locale, setLang, t } from "./i18n";
import { en } from "./locales/en";

afterEach(() => setLang("id"));

describe("t", () => {
  it("bahasa Indonesia tampil apa adanya, variabel diganti", () => {
    expect(getLang()).toBe("id");
    expect(t("Kirim")).toBe("Kirim");
    expect(t("{n} acara diimpor.", { n: 3 })).toBe("3 acara diimpor.");
  });

  it("bahasa Inggris memakai kamus dan disimpan", () => {
    setLang("en");
    expect(t("Kirim")).toBe("Send");
    expect(t("{n} email dihapus permanen.", { n: 2 })).toBe("2 emails deleted permanently.");
    expect(localStorage.getItem("lettra.lang")).toBe("en");
    expect(document.documentElement.lang).toBe("en");
    expect(locale()).toBe("en-GB");
  });

  it("bahasa Inggris: satu benda memakai bentuk tunggal", () => {
    setLang("en");
    expect(t("{n} email ditandai dibaca.", { n: 1 })).toBe("1 email marked as read.");
    expect(t("{n} email ditandai dibaca.", { n: 2 })).toBe("2 emails marked as read.");
    expect(t("{v0} anggota", { v0: 1 })).toBe("1 member");
    expect(t("Template {n}", { n: 1 })).toBe("Template 1");
  });

  it("teks tanpa terjemahan tidak hilang", () => {
    setLang("en");
    expect(t("Teks yang belum ada di kamus")).toBe("Teks yang belum ada di kamus");
  });
});

/** Teks yang memang sama di kedua bahasa (nama, simbol, contoh alamat, tombol pintas). */
const SAME = new Set([
  "&gt;", "&lt;", "Bcc", "Cc", "Cc Bcc", "Email", "Filter", "Folder", "Junk", "Label", "Lettra", "MIT", "Server", "Spam",
  "e", "s", "u", "x", "work", "github.com/afatyoo/Lettra", "https://",
  "j / ↓", "k / ↑", "r / a / f", "nama@contoh.test",
]);

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((d) => {
    const p = join(dir, d.name);
    if (d.isDirectory()) return d.name === "locales" ? [] : sources(p);
    return /\.tsx?$/.test(d.name) && !/\.test\./.test(d.name) ? [p] : [];
  });
}

describe("kamus bahasa Inggris", () => {
  it("setiap teks t() punya terjemahan", () => {
    const missing = new Set<string>();
    for (const file of sources(join(__dirname))) {
      for (const m of readFileSync(file, "utf8").matchAll(/\bt\("((?:[^"\\]|\\.)*)"/g)) {
        const key = JSON.parse(`"${m[1]}"`) as string;
        if (!(key in en) && !SAME.has(key)) missing.add(key);
      }
    }
    expect([...missing]).toEqual([]);
  });

  it("placeholder di terjemahan sama dengan teks asal", () => {
    const names = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
    for (const [id, text] of Object.entries(en)) expect(names(text), id).toEqual(names(id));
  });
});
