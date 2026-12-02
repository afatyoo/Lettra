/// <reference types="node" />
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

// Vitest mengembalikan string kosong untuk impor CSS, jadi berkasnya dibaca langsung.
const css = readFileSync(resolve(process.cwd(), "src/styles.css"), "utf8");

/** Ambil semua deklarasi `--nama: nilai` dari isi sebuah blok. */
function vars(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) out[m[1]] = m[2].trim();
  return out;
}

/** Isi blok CSS yang diawali `selector {` (kurung kurawal seimbang). */
function block(selector: string): string {
  const i = css.indexOf(selector + " {");
  if (i < 0) return "";
  let depth = 0;
  for (let j = css.indexOf("{", i); j < css.length; j++) {
    if (css[j] === "{") depth++;
    if (css[j] === "}" && --depth === 0) return css.slice(css.indexOf("{", i) + 1, j);
  }
  return "";
}

const terang = vars(block(":root"));
const gelapMedia = vars(block("@media (prefers-color-scheme: dark)"));
const gelapManual = vars(block(':root[data-theme="dark"]'));
const terangManual = vars(block(':root[data-theme="light"]'));

describe("palet warna", () => {
  it("palet terang dan gelap punya nama variabel yang sama", () => {
    const warna = ["--ink", "--bg", "--surface", "--hover", "--selected", "--border", "--text", "--text-2", "--text-3", "--accent", "--star", "--danger", "--on-ink"];
    for (const nama of warna) {
      expect(terang[nama], `terang ${nama}`).toBeTruthy();
      expect(gelapMedia[nama], `gelap (sistem) ${nama}`).toBeTruthy();
    }
  });

  it("memilih Gelap secara manual memakai palet gelap yang sama dengan mode gelap sistem", () => {
    expect(Object.keys(gelapManual).length).toBeGreaterThan(0);
    expect(gelapManual).toEqual(gelapMedia);
  });

  it("memilih Terang secara manual memakai palet terang walau sistem sedang gelap", () => {
    expect(terangManual).toEqual(Object.fromEntries(Object.keys(gelapMedia).map((k) => [k, terang[k]])));
  });

  it("mode gelap sistem tidak menimpa pilihan Terang manual", () => {
    expect(css).toMatch(/@media \(prefers-color-scheme: dark\)\s*\{\s*:root:not\(\[data-theme="light"\]\)/);
  });
});
