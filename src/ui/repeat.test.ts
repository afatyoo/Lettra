import { afterEach, describe, expect, it } from "vitest";
import type { RepeatRule } from "../data/backend";
import { setLang } from "../i18n";
import { addDuration, adjustRule, dateMoveBlocked, countEditable, customText, describeRule, repeatChoice, repeatInput, weekdayOf, type Series } from "./repeat";

// 30 Januari 2026 adalah Jumat.
const START = "2026-01-30T09:00:00";
const lastFriday: RepeatRule = { frequency: "monthly", interval: 1, count: null, until: null, byDay: ["fr"], nth: -1 };
const twoWeeks: RepeatRule = { frequency: "weekly", interval: 2, byDay: ["mo", "we"] };
const series = (rules: RepeatRule[], extra: Partial<Series> = {}): Series => ({ start: START, rules, excluded: [], overrides: null, partial: false, ...extra });

afterEach(() => setLang("id"));

describe("repeatChoice", () => {
  it("memilih opsi sederhana hanya bila aturannya sama persis", () => {
    expect(repeatChoice(series([]))).toBe("none");
    expect(repeatChoice(series([{ frequency: "monthly", count: 4 }]))).toBe("monthly");
    expect(repeatChoice(series([{ frequency: "weekly", interval: 1, byDay: ["fr"] }]))).toBe("weekly");
    expect(repeatChoice(series([{ frequency: "weekly", byDay: ["mo"] }]))).toBe("custom");
    expect(repeatChoice(series([lastFriday]))).toBe("custom");
    expect(repeatChoice(series([twoWeeks]))).toBe("custom");
    expect(repeatChoice(series([{ frequency: "daily", until: "2026-06-30T09:00:00" }]))).toBe("custom");
    expect(repeatChoice(series([{ frequency: "hourly" }]))).toBe("custom");
    expect(repeatChoice(series([{ frequency: "monthly" }], { partial: true }))).toBe("custom");
    expect(repeatChoice(series([{ frequency: "daily" }, { frequency: "weekly" }]))).toBe("custom");
  });
  it("jumlah tidak ditawarkan untuk aturan bertanggal akhir atau tidak dikenal", () => {
    expect(countEditable(series([lastFriday]), "custom")).toBe(true);
    expect(countEditable(series([{ ...lastFriday, until: "2026-06-30T09:00:00" }]), "custom")).toBe(false);
    expect(countEditable(series([lastFriday], { partial: true }), "custom")).toBe(false);
    expect(countEditable(null, "weekly")).toBe(true);
    expect(countEditable(null, "none")).toBe(false);
  });
});

describe("teks aturan", () => {
  it("Indonesia", () => {
    expect(customText(series([lastFriday]), START)).toBe("Khusus: Jumat terakhir setiap bulan");
    expect(describeRule(twoWeeks, START)).toBe("setiap 2 minggu pada Senin dan Rabu");
    expect(describeRule({ frequency: "daily", until: "2026-06-30T23:59:59" }, START)).toBe("setiap hari sampai 30 Juni 2026");
    expect(describeRule({ ...lastFriday, byDay: ["mo", "tu", "we", "th", "fr"] }, START)).toBe("hari kerja terakhir setiap bulan");
    expect(describeRule({ ...lastFriday, frequency: "yearly", nth: 2 }, START)).toBe("Jumat kedua bulan Januari setiap tahun");
    expect(customText(series([lastFriday], { partial: true }), START)).toBe("Khusus: aturan dari aplikasi lain");
  });
  it("Inggris", () => {
    setLang("en");
    expect(customText(series([lastFriday]), START)).toBe("Custom: last Friday of every month");
    expect(describeRule(twoWeeks, START)).toBe("every 2 weeks on Monday and Wednesday");
    expect(describeRule({ ...lastFriday, frequency: "yearly", nth: 2 }, START)).toBe("second Friday of January every year");
    expect(describeRule({ ...lastFriday, byDay: ["tu", "th"], nth: 5 }, START)).toBe("Tuesday or Thursday number 5 of every month");
    expect(describeRule({ frequency: "daily", until: "2026-06-30T23:59:59" }, START)).toBe("every day until 30 June 2026");
  });
});

describe("adjustRule", () => {
  it("hari tunggal ikut pindah, beberapa hari tidak", () => {
    const one: RepeatRule = { frequency: "weekly", interval: 2, byDay: ["fr"] };
    expect(adjustRule(one, START, "2026-02-02T09:00:00").byDay).toEqual(["mo"]);
    expect(adjustRule(twoWeeks, START, "2026-02-02T09:00:00")).toBe(twoWeeks);
    expect(adjustRule(one, START, "2026-02-06T09:00:00")).toBe(one);
  });
  it("batas akhir ikut jam mulai yang lebih lambat", () => {
    const r: RepeatRule = { frequency: "daily", until: "2026-06-30T09:00:00" };
    expect(adjustRule(r, START, "2026-01-30T11:00:00").until).toBe("2026-06-30T11:00:00");
    expect(adjustRule(r, START, "2026-01-30T08:00:00")).toBe(r);
    const end: RepeatRule = { frequency: "daily", until: "2026-06-30T23:59:59" };
    expect(adjustRule(end, START, "2026-01-30T11:00:00")).toBe(end);
  });
});

describe("repeatInput", () => {
  const s = series([lastFriday], {
    excluded: ["2026-02-27T09:00:00"],
    overrides: { "2026-02-27T09:00:00": { excluded: true }, "2026-03-27T09:00:00": { title: "Pindah" }, "2026-04-01T15:00:00": { title: "Tambahan" } },
  });
  it("acara baru hanya mengirim pilihan sederhana", () => {
    expect(repeatInput(null, { repeat: "weekly", repeatCount: "3", start: START })).toEqual({ repeat: "weekly", repeatCount: 3 });
    expect(repeatInput(null, { repeat: "none", repeatCount: "3", start: START }).repeatCount).toBeNull();
  });
  it("tidak disentuh: aturan lengkap, tanda keep, tanpa overrides", () => {
    const r = repeatInput(s, { repeat: "custom", repeatCount: "", start: START });
    expect(r).toEqual({ repeat: "monthly", repeatCount: null, recurrence: "keep", rules: [lastFriday], excluded: ["2026-02-27T09:00:00"] });
  });
  it("jam berubah: kunci ikut jam baru, kunci dengan jam lain tetap", () => {
    const r = repeatInput(s, { repeat: "custom", repeatCount: "", start: "2026-01-30T11:00:00" });
    expect(r.recurrence).toBe("keep");
    expect(r.excluded).toEqual(["2026-02-27T11:00:00"]);
    expect(r.overrides).toEqual({ "2026-02-27T11:00:00": { excluded: true }, "2026-03-27T11:00:00": { title: "Pindah" }, "2026-04-01T15:00:00": { title: "Tambahan" } });
  });
  it("tanggal berubah pada aturan berbyDay: aturan dikirim, kunci tetap", () => {
    const r = repeatInput(s, { repeat: "custom", repeatCount: "", start: "2026-01-23T09:00:00" });
    expect(r.recurrence).toBe("adjust");
    expect(r.excluded).toEqual(["2026-02-27T09:00:00"]);
    expect(r.overrides).toBeUndefined();
  });
  it("hari mulai pindah: adjust, kunci ikut bergeser", () => {
    const w = series([{ frequency: "weekly", byDay: ["fr"] }], { excluded: ["2026-02-06T09:00:00"], overrides: { "2026-02-06T09:00:00": { excluded: true }, "2026-02-13T15:00:00": { title: "x" } } });
    const r = repeatInput(w, { repeat: "weekly", repeatCount: "", start: "2026-02-02T10:00:00" });
    expect(r.recurrence).toBe("adjust");
    expect(r.rules).toEqual([{ frequency: "weekly", byDay: ["mo"] }]);
    expect(r.excluded).toEqual(["2026-02-09T10:00:00"]);
    expect(r.overrides).toEqual({ "2026-02-09T10:00:00": { excluded: true }, "2026-02-16T15:00:00": { title: "x" } });
  });
  it("tanggal pindah pada aturan tanpa byDay: aturan dikirim, kunci ikut bergeser", () => {
    const m = series([{ frequency: "monthly" }], { start: "2026-01-15T09:00:00", excluded: ["2026-03-15T09:00:00"] });
    const r = repeatInput(m, { repeat: "monthly", repeatCount: "", start: "2026-01-20T09:00:00" });
    expect(r).toMatchObject({ recurrence: "adjust", rules: [{ frequency: "monthly" }], excluded: ["2026-03-20T09:00:00"] });
  });
  it("tanggal pindah pada aturan yang tidak dipahami penuh diblokir", () => {
    const p = series([{ frequency: "monthly" }], { partial: true });
    expect(dateMoveBlocked(p, "custom", "2026-02-02T09:00:00")).toBe(true);
    expect(dateMoveBlocked(p, "custom", "2026-01-30T11:00:00")).toBe(false);
    expect(dateMoveBlocked(p, "weekly", "2026-02-02T09:00:00")).toBe(false);
    expect(dateMoveBlocked(series([lastFriday]), "custom", "2026-02-02T09:00:00")).toBe(false);
  });
  it("jumlah berubah: pola lain dan pengecualian tetap", () => {
    const r = repeatInput(s, { repeat: "custom", repeatCount: "6", start: START });
    expect(r.recurrence).toBe("adjust");
    expect(r.rules).toEqual([{ ...lastFriday, count: 6 }]);
    expect(r.repeatCount).toBe(6);
    expect(r.excluded).toEqual(["2026-02-27T09:00:00"]);
  });
  it("jumlah besar yang tidak diubah tidak ditolak batas form", () => {
    const r = repeatInput(series([{ frequency: "daily", count: 730 }]), { repeat: "daily", repeatCount: "730", start: START });
    expect(r).toMatchObject({ recurrence: "keep", repeatCount: null, rules: [{ frequency: "daily", count: 730 }] });
  });
  it("pilihan diganti atau dimatikan: aturan dan pengecualian lama dibuang", () => {
    expect(repeatInput(s, { repeat: "weekly", repeatCount: "4", start: START })).toEqual({ repeat: "weekly", repeatCount: 4, recurrence: "replace", excluded: [] });
    expect(repeatInput(s, { repeat: "none", repeatCount: "4", start: START })).toEqual({ repeat: "none", repeatCount: null, recurrence: "replace", excluded: [] });
  });
  it("aturan yang tidak dipahami penuh tidak pernah ditulis ulang", () => {
    const p = series([{ frequency: "weekly", byDay: ["fr"] }], { partial: true });
    expect(repeatInput(p, { repeat: "custom", repeatCount: "", start: "2026-01-30T10:00:00" }).recurrence).toBe("keep");
  });
});

it("weekdayOf dan addDuration", () => {
  expect(weekdayOf(START)).toBe("fr");
  expect(addDuration("2026-03-28T23:30:00", "PT90M")).toBe("2026-03-29T01:00:00");
  expect(addDuration("2026-03-28T00:00:00", "P1D")).toBe("2026-03-29T00:00:00");
  expect(addDuration("2026-03-28T00:00:00", "aneh")).toBeNull();
});
