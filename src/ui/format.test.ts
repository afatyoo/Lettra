import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { avatarColor, formatBytes, groupLabel, initials, longTime, shortTime } from "./format";

describe("initials", () => {
  it("memakai huruf pertama dua kata", () => {
    expect(initials("Budi Santoso")).toBe("BS");
    expect(initials("budi santoso")).toBe("BS");
  });

  it("memakai satu huruf untuk satu kata", () => {
    expect(initials("Rina")).toBe("R");
  });

  it("memberi tanda tanya kalau nama kosong", () => {
    expect(initials("")).toBe("?");
    expect(initials("   ")).toBe("?");
  });

  it("mengabaikan spasi berlebih", () => {
    expect(initials("  Andi   Pratama  ")).toBe("AP");
  });
});

describe("avatarColor", () => {
  it("selalu sama untuk nama yang sama", () => {
    expect(avatarColor("Sari Wijaya")).toEqual(avatarColor("Sari Wijaya"));
  });

  it("memberi warna berbeda untuk nama berbeda", () => {
    expect(avatarColor("Sari")).not.toEqual(avatarColor("Budi"));
  });

  it("memakai warna dari daftar", () => {
    const { background, color } = avatarColor("Tim IT");
    expect(background).toMatch(/^#[0-9a-f]{6}$/);
    expect(color).toMatch(/^#[0-9a-f]{6}$/);
  });
});

describe("groupLabel", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 11, 2, 12, 0, 0));
  });
  afterEach(() => vi.useRealTimers());

  const at = (d: Date) => d.toISOString();

  it("mengenali hari ini", () => {
    expect(groupLabel(at(new Date(2026, 11, 2, 8, 0, 0)))).toBe("Hari ini");
  });

  it("mengenali kemarin", () => {
    expect(groupLabel(at(new Date(2026, 11, 1, 23, 0, 0)))).toBe("Kemarin");
  });

  it("mengenali minggu ini", () => {
    expect(groupLabel(at(new Date(2026, 10, 29, 9, 0, 0)))).toBe("Minggu ini");
  });

  it("sisanya lebih lama", () => {
    expect(groupLabel(at(new Date(2026, 10, 1, 9, 0, 0)))).toBe("Lebih lama");
  });
});

describe("waktu", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 11, 2, 12, 0, 0));
  });
  afterEach(() => vi.useRealTimers());

  it("shortTime memakai jam untuk hari ini", () => {
    const out = shortTime(new Date(2026, 11, 2, 9, 30, 0).toISOString());
    expect(out).toMatch(/\d{2}[.:]\d{2}/);
  });

  it("shortTime memakai tanggal untuk email lama", () => {
    const out = shortTime(new Date(2026, 9, 5, 9, 30, 0).toISOString());
    expect(out).not.toMatch(/^\d{2}[.:]\d{2}$/);
  });

  it("longTime memuat tahun", () => {
    expect(longTime(new Date(2026, 11, 1, 20, 30, 0).toISOString())).toContain("2026");
  });
});

describe("formatBytes", () => {
  it("memakai satuan yang masuk akal", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1024)).toBe("1.0 KB");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(1503238553)).toBe("1.4 GB");
  });
});
