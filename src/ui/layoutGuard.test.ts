/// <reference types="node" />
import { readFileSync, readdirSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const dir = resolve(process.cwd(), "src/ui");
const sumber = (nama: string) => readFileSync(resolve(dir, nama), "utf8");

describe("penjaga tata letak", () => {
  it("Pengaturan tidak memakai .field milik jendela Tulis (tinggi tetap 40px, label 48px)", () => {
    expect(sumber("SettingsDialog.tsx")).not.toMatch(/className="field"/);
  });

  it("form yang masih memakai .field punya aturan lebar label sendiri", () => {
    const css = readFileSync(resolve(process.cwd(), "src/styles.css"), "utf8");
    const pemakai = readdirSync(dir)
      .filter((f) => f.endsWith(".tsx") && !f.endsWith(".test.tsx"))
      .filter((f) => /className="field"/.test(sumber(f)));
    // Composer memang pemilik .field. Calendar dan Contacts harus mengganti lebar labelnya.
    expect(pemakai).toContain("Composer.tsx");
    for (const wadah of ["cal-dialog", "contact-form"]) {
      // Aturan boleh berupa daftar pemilih: `.a .field > label, .b .field > label { ... }`.
      const aturan = new RegExp(`[^{}]*\\.${wadah} \\.field > label[^{]*\\{[^}]*flex: 0 0 (\\d+)px`).exec(css);
      expect(aturan, `aturan label untuk .${wadah}`).not.toBeNull();
      expect(Number(aturan![1])).toBeGreaterThanOrEqual(72);
    }
  });

  it("dialog Pengaturan memakai baris pengaturan sendiri dan label tidak boleh sempit", () => {
    expect(sumber("SettingsDialog.tsx")).toContain('className="setting-row');
    const css = readFileSync(resolve(process.cwd(), "src/styles.css"), "utf8");
    const aturan = /\.setting-row > label \{[^}]*flex: 0 0 (\d+)px/.exec(css);
    expect(aturan, "aturan label .setting-row hilang").not.toBeNull();
    expect(Number(aturan![1])).toBeGreaterThanOrEqual(120);
  });

  it("Kontak dan Kalender membentang di kolom 2 sampai akhir grid aplikasi", () => {
    // .app adalah grid empat kolom (rail, sidebar, daftar, panel baca). Tanpa penempatan ini wadah
    // tersangkut di satu kolom (340px) dan panel detailnya terjepit.
    const css = readFileSync(resolve(process.cwd(), "src/styles.css"), "utf8");
    expect(css).toMatch(/\.app \{[^}]*grid-template-columns: 60px 228px var\(--list-w, 340px\) 1fr/);
    expect(css).toMatch(/\.contacts,\s*\.calendar \{[^}]*grid-column: 2 \/ -1/);
  });
  it("form Tambah akun punya label sendiri yang cukup lebar dan input yang boleh menyusut", () => {
    expect(sumber("AccountSwitcher.tsx")).not.toMatch(/className="field"/);
    const css = readFileSync(resolve(process.cwd(), "src/styles.css"), "utf8");
    const label = /\.account-row > span \{[^}]*flex: 0 0 (\d+)px/.exec(css);
    expect(label, "aturan label .account-row hilang").not.toBeNull();
    expect(Number(label![1])).toBeGreaterThanOrEqual(76);
    expect(css).toMatch(/\.account-row > input \{[^}]*min-width: 0/);
  });
  it("Kalender boleh menyusut supaya grid jam minggu/hari bisa digulir", () => {
    // Tanpa min-height 0 wadah kalender ikut setinggi 24 jam dan seluruh halaman memanjang.
    const css = readFileSync(resolve(process.cwd(), "src/styles.css"), "utf8");
    expect(css).toMatch(/\.calendar, \.cal-main \{[^}]*min-height: 0/);
    expect(css).toMatch(/\.week-body \{[^}]*overflow-y: auto/);
    expect(css).toMatch(/\.cal-views button \{[^}]*white-space: nowrap/);
  });
});
