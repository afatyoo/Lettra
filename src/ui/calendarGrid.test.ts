import { describe, expect, it } from "vitest";
import {
  formatMonthTitle,
  isSameDay,
  minutesToDuration,
  monthGrid,
  monthRangeUtc,
  toDateInput,
  weekDays,
  weekRangeUtc,
  dayRangeUtc,
  daysOf,
  layoutDay,
  floorHalfHour,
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

const lokal = (y: number, m: number, d: number, h = 0, min = 0) => new Date(y, m, d, h, min);
const ev = (id: string, s: Date, e: Date, allDay = false) => ({ id, startUtc: s.toISOString(), endUtc: e.toISOString(), allDay });

describe("weekDays dan rentang", () => {
  it("minggu Senin pertama, melewati batas bulan", () => {
    const days = weekDays(lokal(2026, 11, 31));
    expect(days.map(toDateInput)).toEqual(["2026-12-28", "2026-12-29", "2026-12-30", "2026-12-31", "2027-01-01", "2027-01-02", "2027-01-03"]);
    expect(weekDays(lokal(2027, 0, 3))[0].getDate()).toBe(28);
  });

  it("rentang minggu dan hari menutupi hari lokal", () => {
    const w = weekRangeUtc(lokal(2026, 11, 3));
    expect(w.from).toBe(lokal(2026, 10, 30).toISOString());
    expect(w.to).toBe(lokal(2026, 11, 7).toISOString());
    const d = dayRangeUtc(lokal(2026, 11, 3, 15));
    expect(d.from).toBe(lokal(2026, 11, 3).toISOString());
    expect(d.to).toBe(lokal(2026, 11, 4).toISOString());
  });
});

describe("layoutDay", () => {
  const hari = lokal(2026, 11, 3);

  it("tanpa tumpang tindih satu kolom", () => {
    const { timed } = layoutDay([ev("a", lokal(2026, 11, 3, 9), lokal(2026, 11, 3, 10)), ev("b", lokal(2026, 11, 3, 10), lokal(2026, 11, 3, 11))], hari);
    expect(timed.map((p) => [p.item.id, p.top, p.height, p.column, p.columns])).toEqual([["a", 540, 60, 0, 1], ["b", 600, 60, 0, 1]]);
  });

  it("dua acara bertumpuk berbagi dua kolom", () => {
    const { timed } = layoutDay([ev("a", lokal(2026, 11, 3, 9), lokal(2026, 11, 3, 11)), ev("b", lokal(2026, 11, 3, 10), lokal(2026, 11, 3, 12))], hari);
    expect(timed.map((p) => [p.item.id, p.column, p.columns])).toEqual([["a", 0, 2], ["b", 1, 2]]);
  });

  it("rantai tiga: kolom bebas dipakai ulang", () => {
    const { timed } = layoutDay([
      ev("a", lokal(2026, 11, 3, 9), lokal(2026, 11, 3, 10)),
      ev("b", lokal(2026, 11, 3, 9, 30), lokal(2026, 11, 3, 11)),
      ev("c", lokal(2026, 11, 3, 10, 15), lokal(2026, 11, 3, 12)),
    ], hari);
    const by = Object.fromEntries(timed.map((p) => [p.item.id, p]));
    expect(by.a.column).toBe(0);
    expect(by.b.column).toBe(1);
    expect(by.c.column).toBe(0);
    expect(timed.every((p) => p.columns === 2)).toBe(true);
  });

  it("acara melewati tengah malam dipotong ke hari itu", () => {
    const { timed } = layoutDay([ev("a", lokal(2026, 11, 2, 22), lokal(2026, 11, 3, 2)), ev("b", lokal(2026, 11, 3, 23), lokal(2026, 11, 4, 1))], hari);
    expect(timed[0].top).toBe(0);
    expect(timed[0].height).toBe(120);
    expect(timed[1].top).toBe(1380);
    expect(timed[1].height).toBe(60);
  });

  it("tinggi minimum 20 menit dan acara seharian dipisah", () => {
    const { timed, allDay } = layoutDay([
      ev("a", lokal(2026, 11, 3, 9), lokal(2026, 11, 3, 9, 5)),
      ev("libur", lokal(2026, 11, 3), lokal(2026, 11, 4), true),
      ev("kemarin", lokal(2026, 11, 2, 8), lokal(2026, 11, 2, 9)),
    ], hari);
    expect(timed).toHaveLength(1);
    expect(timed[0].height).toBe(20);
    expect(allDay.map((a) => a.id)).toEqual(["libur"]);
  });

  it("floorHalfHour", () => {
    expect(toDateInput(floorHalfHour(lokal(2026, 11, 3, 9, 47)))).toBe("2026-12-03");
    expect(floorHalfHour(lokal(2026, 11, 3, 9, 47)).getMinutes()).toBe(30);
    expect(floorHalfHour(lokal(2026, 11, 3, 9, 12)).getMinutes()).toBe(0);
  });
});

describe("daysOf", () => {
  const d = (month: number, day: number, hour = 0) => new Date(2026, month, day, hour).toISOString();
  const range = { from: d(11, 1), to: d(12, 1) };

  it("akhir eksklusif, dan dipotong ke rentang yang dimuat", () => {
    expect(daysOf(d(11, 3), d(11, 5), range)).toEqual(["2026-12-03", "2026-12-04"]);
    expect(daysOf(d(11, 3, 22), d(11, 4, 2), range)).toEqual(["2026-12-03", "2026-12-04"]);
    expect(daysOf(d(11, 3, 9), d(11, 3, 9), range)).toEqual(["2026-12-03"]);
    expect(daysOf(d(10, 28), d(11, 3), range)).toEqual(["2026-12-01", "2026-12-02"]);
    expect(daysOf(d(11, 31), d(12, 9), range)).toEqual(["2026-12-31"]);
  });

  it("acara di luar rentang tetap di harinya sendiri", () => {
    expect(daysOf(d(10, 3, 9), d(10, 3, 10), range)).toEqual(["2026-11-03"]);
  });
});
