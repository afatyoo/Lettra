import { t } from "../i18n";
/** Hitungan tanggal untuk tampilan kalender bulanan. Semua tanggal memakai waktu lokal. */

const MONTHS = [
  "Januari", "Februari", "Maret", "April", "Mei", "Juni",
  "Juli", "Agustus", "September", "Oktober", "November", "Desember",
];

export const WEEKDAYS = ["Sen", "Sel", "Rab", "Kam", "Jum", "Sab", "Min"];

/** 42 tanggal (6 minggu) mulai hari Senin yang menutupi bulan `month` (0-11). */
export function monthGrid(year: number, month: number): Date[] {
  const first = new Date(year, month, 1);
  // getDay(): 0 = Minggu. Ubah supaya Senin = 0.
  const offset = (first.getDay() + 6) % 7;
  const start = new Date(year, month, 1 - offset);
  const out: Date[] = [];
  for (let i = 0; i < 42; i += 1) {
    out.push(new Date(start.getFullYear(), start.getMonth(), start.getDate() + i));
  }
  return out;
}

export function isSameDay(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

/** Rentang UTC yang menutupi seluruh grid, dalam bentuk RFC 3339. */
export function monthRangeUtc(year: number, month: number): { from: string; to: string } {
  const grid = monthGrid(year, month);
  const from = grid[0];
  const to = new Date(grid[41].getFullYear(), grid[41].getMonth(), grid[41].getDate() + 1);
  return { from: from.toISOString(), to: to.toISOString() };
}

export function formatMonthTitle(date: Date): string {
  return `${t(MONTHS[date.getMonth()])} ${date.getFullYear()}`;
}

/** "YYYY-MM-DD" untuk input tanggal. */
export function toDateInput(date: Date): string {
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${date.getFullYear()}-${month}-${day}`;
}

/** "HH:MM" untuk input waktu. */
export function toTimeInput(date: Date): string {
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
}

/** Ubah selisih menit menjadi durasi ISO 8601 sederhana. */
export function minutesToDuration(minutes: number): string {
  const total = Math.max(1, Math.round(minutes));
  const days = Math.floor(total / 1440);
  const rest = total % 1440;
  const hours = Math.floor(rest / 60);
  const mins = rest % 60;
  let out = "P";
  if (days > 0) out += `${days}D`;
  if (hours > 0 || mins > 0) {
    out += "T";
    if (hours > 0) out += `${hours}H`;
    if (mins > 0) out += `${mins}M`;
  }
  return out === "P" ? "PT1M" : out;
}

/** 7 tanggal lokal, Senin sampai Minggu, untuk minggu yang memuat `date`. */
export function weekDays(date: Date): Date[] {
  const offset = (date.getDay() + 6) % 7;
  const out: Date[] = [];
  for (let i = 0; i < 7; i += 1) out.push(new Date(date.getFullYear(), date.getMonth(), date.getDate() - offset + i));
  return out;
}

/** Rentang UTC (RFC 3339) yang menutupi minggu lokal berisi `date`. */
export function weekRangeUtc(date: Date): { from: string; to: string } {
  const days = weekDays(date);
  const end = new Date(days[6].getFullYear(), days[6].getMonth(), days[6].getDate() + 1);
  return { from: days[0].toISOString(), to: end.toISOString() };
}

/** Rentang UTC (RFC 3339) yang menutupi hari lokal `date`. */
export function dayRangeUtc(date: Date): { from: string; to: string } {
  const start = new Date(date.getFullYear(), date.getMonth(), date.getDate());
  const end = new Date(date.getFullYear(), date.getMonth(), date.getDate() + 1);
  return { from: start.toISOString(), to: end.toISOString() };
}

/** Tanggal lokal ("YYYY-MM-DD") yang dilewati acara. Akhirnya eksklusif, dan dipotong ke rentang yang dimuat. */
export function daysOf(startUtc: string, endUtc: string, range: { from: string; to: string }): string[] {
  const start = new Date(startUtc);
  // Rentang baru belum dimuat: acara lama tetap di harinya sendiri.
  if (Date.parse(endUtc) <= Date.parse(range.from) || start.getTime() >= Date.parse(range.to)) return [toDateInput(start)];
  const end = Math.min(Date.parse(endUtc), Date.parse(range.to));
  const first = new Date(Math.max(start.getTime(), Date.parse(range.from)));
  const out: string[] = [];
  let day = new Date(first.getFullYear(), first.getMonth(), first.getDate());
  do {
    out.push(toDateInput(day));
    day = new Date(day.getFullYear(), day.getMonth(), day.getDate() + 1);
  } while (day.getTime() < end);
  return out;
}

export type Timed = { startUtc: string; endUtc: string; allDay: boolean };
export type Placed<T> = { item: T; top: number; height: number; column: number; columns: number };

export const MIN_BLOCK_MINUTES = 20;

/**
 * Letak acara berjam pada satu hari: `top` dan `height` dalam menit dari 00:00, dipotong ke hari itu.
 * Acara yang bertumpuk berbagi kelompok; masing-masing mendapat kolom bebas terendah.
 */
export function layoutDay<T extends Timed>(items: T[], dayStart: Date): { timed: Placed<T>[]; allDay: T[] } {
  const dayMs = dayStart.getTime();
  const nextDay = new Date(dayStart.getFullYear(), dayStart.getMonth(), dayStart.getDate() + 1).getTime();
  const dayMinutes = Math.round((nextDay - dayMs) / 60000);
  const allDay: T[] = [];
  const spans: { item: T; start: number; end: number }[] = [];
  for (const item of items) {
    const s = new Date(item.startUtc).getTime();
    const e = new Date(item.endUtc).getTime();
    if (e <= dayMs && s < dayMs) continue;
    if (s >= nextDay) continue;
    if (item.allDay) { allDay.push(item); continue; }
    const start = Math.max(0, (s - dayMs) / 60000);
    const end = Math.min(dayMinutes, Math.max(start, (e - dayMs) / 60000));
    spans.push({ item, start, end: Math.max(end, Math.min(dayMinutes, start + MIN_BLOCK_MINUTES)) });
  }
  spans.sort((a, b) => a.start - b.start || b.end - a.end);
  const out: Placed<T>[] = [];
  let group: { placed: Placed<T>; end: number }[] = [];
  let groupEnd = -1;
  const flush = () => {
    const columns = group.reduce((n, g) => Math.max(n, g.placed.column + 1), 0);
    for (const g of group) { g.placed.columns = columns; out.push(g.placed); }
    group = [];
  };
  for (const span of spans) {
    if (group.length > 0 && span.start >= groupEnd) flush();
    const busy = new Set(group.filter((g) => g.end > span.start).map((g) => g.placed.column));
    let column = 0;
    while (busy.has(column)) column += 1;
    const height = Math.max(MIN_BLOCK_MINUTES, span.end - span.start);
    group.push({ placed: { item: span.item, top: span.start, height, column, columns: 1 }, end: span.end });
    groupEnd = Math.max(groupEnd, span.end);
  }
  if (group.length > 0) flush();
  return { timed: out, allDay };
}

/** Bulatkan ke bawah ke kelipatan 30 menit. */
export function floorHalfHour(date: Date): Date {
  const d = new Date(date);
  d.setMinutes(d.getMinutes() < 30 ? 0 : 30, 0, 0);
  return d;
}
