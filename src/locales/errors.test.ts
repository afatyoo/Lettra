import { afterEach, describe, expect, it } from "vitest";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { setLang } from "../i18n";
import { errorText, isRustError, RUST_EN, translateRust } from "./errors";

afterEach(() => setLang("id"));

describe("pesan dari Rust", () => {
  it("bahasa Indonesia tidak diubah", () => {
    expect(translateRust("Alamat email tidak valid")).toBe("Alamat email tidak valid");
  });

  it("bahasa Inggris: pesan tetap dan pesan dengan bagian yang berubah", () => {
    setLang("en");
    expect(translateRust("Sesi login berakhir, masuk lagi.")).toBe("Your session ended, sign in again.");
    expect(translateRust("Alamat email tidak valid: x@")).toBe("Invalid email address: x@");
    expect(translateRust("Paling banyak 500 kontak sekali impor")).toBe("At most 500 contacts per import");
    expect(translateRust("Server menolak (invalidProperties): judul kosong")).toBe("The server refused (invalidProperties): judul kosong");
    expect(translateRust("Database ini dibuat oleh Lettra yang lebih baru (versi 9, aplikasi ini mengenal sampai 5). Perbarui Lettra."))
      .toBe("This database was made by a newer Lettra (version 9, this app knows up to 5). Update Lettra.");
  });

  it("pesan yang tidak dikenali tampil apa adanya", () => {
    setLang("en");
    expect(translateRust('Email "Rapat" sudah dihapus di server, perubahan dibatalkan (dan 2 lainnya)'))
      .toBe('"Rapat" was already deleted on the server, the change was dropped (and 2 more)');
    expect(translateRust('Perubahan pada "(tanpa subjek)" ditolak server: forbidden'))
      .toBe('The server refused the change to "(tanpa subjek)": forbidden');
    expect(translateRust("connection reset by peer")).toBe("connection reset by peer");
  });

  it("errorText menerima string, Error, dan nilai lain", () => {
    setLang("en");
    expect(errorText("Belum masuk")).toBe("Not signed in");
    expect(errorText(new Error("Belum masuk"))).toBe("Not signed in");
    expect(errorText(42)).toBe("42");
  });

  it("placeholder di terjemahan sama dengan teks asal", () => {
    const names = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
    for (const [id, en] of RUST_EN) expect(names(en), id).toEqual(names(id));
  });

  it("setiap pesan error di kode Rust punya terjemahan", () => {
    const known = RUST_EN.map(([id]) => new RegExp("^" + id.replace(/[.*+?^$()|[\]\\]/g, "\\$&").replace(/\\?\{\w*\\?\}|\{\w*\}/g, ".+") + "$", "s"));
    const dir = join(__dirname, "..", "..", "src-tauri", "src");
    const files = (d: string): string[] => readdirSync(d, { withFileTypes: true }).flatMap((e) =>
      e.isDirectory() ? files(join(d, e.name)) : e.name.endsWith(".rs") ? [join(d, e.name)] : []);
    const missing: string[] = [];
    for (const f of files(dir)) {
      const src = readFileSync(f, "utf8").split("#[cfg(test)]")[0];
      for (const m of src.matchAll(/Err\((?:format!\()?"((?:[^"\\]|\\.)*)"/g)) {
        const msg = m[1].replace(/\{[^}]*\}/g, "X");
        if (/^[A-Z][a-z]/.test(msg) && /[a-z]{3} [a-z]{2}/.test(msg) && !known.some((re) => re.test(msg))) missing.push(`${f.split("src/").pop()}: ${m[1]}`);
      }
    }
    expect(missing).toEqual([]);
  });

  it("isRustError mengenali pesan yang sudah diterjemahkan invoke, dan teksnya memang ada di Rust", () => {
    const rust = readFileSync(join(__dirname, "..", "..", "src-tauri", "src", "pim_sync.rs"), "utf8");
    for (const m of ["Tugas tidak ditemukan", "Tugas ini sudah diubah di tempat lain", "Catatan tidak ditemukan", "Catatan ini sudah diubah di perangkat lain. Muat versi terbaru dulu."]) {
      expect(rust).toContain(`"${m}"`);
      for (const lang of ["id", "en"] as const) {
        setLang(lang);
        expect(isRustError(errorText(m), m)).toBe(true);
      }
    }
    expect(isRustError("Server tidak menjawab", "Tugas tidak ditemukan")).toBe(false);
  });
});
