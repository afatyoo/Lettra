import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(join(__dirname, "..", "styles.css"), "utf8");

function lum(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const v = parseInt(hex.slice(i, i + 2), 16) / 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function ratio(a: string, b: string): number {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

/** Semua blok yang mendefinisikan token warna (terang, gelap sistem, gelap paksa, terang paksa). */
function themes(): Record<string, string>[] {
  return [...css.matchAll(/\{([^{}]*--text-3:[^{}]*)\}/g)].map((m) =>
    Object.fromEntries([...m[1].matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})/gi)].map((x) => [x[1], x[2]])));
}

describe("kontras warna (WCAG AA)", () => {
  it("ada empat set token warna", () => {
    expect(themes()).toHaveLength(4);
  });

  it("teks biasa dan teks redup minimal 4.5:1 di latar dan permukaan", () => {
    for (const th of themes()) {
      for (const fg of ["text", "text-2", "text-3"]) {
        for (const bg of ["bg", "surface"]) {
          expect(ratio(th[fg], th[bg]), `${fg} di ${bg} (${th[fg]} / ${th[bg]})`).toBeGreaterThanOrEqual(4.5);
        }
      }
    }
  });

  it("teks di atas warna aksen minimal 4.5:1", () => {
    for (const th of themes()) expect(ratio(th["on-accent"], th.accent), th.accent).toBeGreaterThanOrEqual(4.5);
  });
});
