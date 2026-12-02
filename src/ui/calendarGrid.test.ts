import { describe, expect, it } from "vitest";
import {
  formatMonthTitle,
  isSameDay,
  minutesToDuration,
  monthGrid,
  monthRangeUtc,
  toDateInput,
} from "./calendarGrid";

describe("monthGrid", () => {
  it("Desember 2026 dimulai Senin 30 November", () => {
    const grid = monthGrid(2026, 11);
    expect(grid).toHaveLength(42);
    expect(toDateInput(grid[0])).toBe("2026-11-30");
    expect(grid[0].getDay()).toBe(1);
  });

  it("memuat seluruh hari bulan berjalan", () => {
    const grid = monthGrid(2026, 11);
    const hari = grid.filter((d) => d.getMonth() === 11).map((d) => d.getDate());
    expect(hari[0]).toBe(1);
    expect(hari[hari.length - 1]).toBe(31);
    expect(hari).toHaveLength(31);
  });

  it("Februari tahun kabisat punya 29 hari", () => {
    const grid = monthGrid(2028, 1);
    const hari = grid.filter((d) => d.getMonth() === 1);
    expect(hari).toHaveLength(29);
  });
});

describe("monthRangeUtc", () => {
  it("menutupi seluruh 42 hari grid", () => {
    const { from, to } = monthRangeUtc(2026, 11);
    const mulai = new Date(from);
    const selesai = new Date(to);
    expect(toDateInput(mulai)).toBe("2026-11-30");
    expect(toDateInput(selesai)).toBe("2027-01-11");
    const hari = Math.round((selesai.getTime() - mulai.getTime()) / 86400000);
    expect(hari).toBe(42);
  });
});

describe("judul dan tanggal", () => {
  it("judul bulan dalam bahasa Indonesia", () => {
    expect(formatMonthTitle(new Date(2026, 11, 1))).toBe("Desember 2026");
    expect(formatMonthTitle(new Date(2027, 0, 1))).toBe("Januari 2027");
  });

  it("isSameDay hanya benar untuk tanggal yang sama", () => {
    expect(isSameDay(new Date(2026, 11, 3, 8), new Date(2026, 11, 3, 22))).toBe(true);
    expect(isSameDay(new Date(2026, 11, 3), new Date(2026, 11, 4))).toBe(false);
  });
});

describe("minutesToDuration", () => {
  it("menghasilkan bentuk ISO 8601", () => {
    expect(minutesToDuration(60)).toBe("PT1H");
    expect(minutesToDuration(90)).toBe("PT1H30M");
    expect(minutesToDuration(45)).toBe("PT45M");
    expect(minutesToDuration(1440)).toBe("P1D");
    expect(minutesToDuration(1560)).toBe("P1DT2H");
  });
});
