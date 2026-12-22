import type { CalendarEvent, EventInput, RepeatRule } from "../data/backend";
import { locale, t } from "../i18n";

/** Nilai pilihan "Ulangi" untuk aturan yang tidak bisa dinyatakan pilihan sederhana. */
export const CUSTOM = "custom";

const SIMPLE = ["daily", "weekly", "monthly", "yearly"];
const DAYS = ["mo", "tu", "we", "th", "fr", "sa", "su"];
const WORKDAYS = "mo,tu,we,th,fr";
const WEEKEND = "sa,su";

/** Pengulangan seri saat form dibuka. */
export type Series = {
  start: string;
  rules: RepeatRule[];
  excluded: string[];
  overrides: unknown;
  /** Aturan di server memuat bagian yang tidak dikenal Lettra. */
  partial: boolean;
};

export function seriesOf(ev: CalendarEvent | null, start: string): Series {
  return {
    start,
    rules: (ev?.rules ?? []) as RepeatRule[],
    excluded: ev?.excluded ?? [],
    overrides: ev?.overrides ?? null,
    partial: ev?.rulesPartial ?? false,
  };
}

/** Kode hari ("mo".."su") dari waktu lokal "YYYY-MM-DDTHH:MM:SS". */
export function weekdayOf(local: string): string {
  const d = new Date(`${local.slice(0, 10)}T00:00:00Z`);
  return Number.isNaN(d.getTime()) ? "" : DAYS[(d.getUTCDay() + 6) % 7];
}

function isSimple(rule: RepeatRule, start: string): boolean {
  const days = rule.byDay ?? [];
  return SIMPLE.includes(rule.frequency) && (rule.interval ?? 1) <= 1 && !rule.until && rule.nth == null
    && (days.length === 0 || (rule.frequency === "weekly" && days.length === 1 && days[0] === weekdayOf(start)));
}

/** Hanya satu aturan yang dipahami penuh yang boleh diubah sebagian (jumlah, hari, batas akhir). */
function editableRule(s: Series): RepeatRule | null {
  return s.rules.length === 1 && !s.partial && SIMPLE.includes(s.rules[0].frequency) ? s.rules[0] : null;
}

/** Pilihan form untuk seri ini. */
export function repeatChoice(s: Series): string {
  if (s.rules.length === 0) return "none";
  const rule = editableRule(s);
  return rule && isSimple(rule, s.start) ? rule.frequency : CUSTOM;
}

export function repeatCountText(s: Series): string {
  const count = s.rules.length === 1 ? s.rules[0].count : null;
  return count ? String(count) : "";
}

/** Jumlah tidak ditawarkan bila aturan berakhir pada tanggal, atau tidak dipahami penuh. */
export function countEditable(s: Series | null, repeat: string): boolean {
  if (repeat === "none") return false;
  if (repeat !== CUSTOM) return true;
  const rule = s && editableRule(s);
  return !!rule && !rule.until;
}

/** Aturan yang disesuaikan bila awal seri pindah hari atau jam. Objek yang sama bila tidak ada yang berubah. */
export function adjustRule(rule: RepeatRule, from: string, to: string): RepeatRule {
  let out = rule;
  const before = weekdayOf(from);
  const after = weekdayOf(to);
  if (rule.frequency === "weekly" && rule.byDay?.length === 1 && rule.byDay[0] === before && before !== after) {
    out = { ...out, byDay: [after] };
  }
  // Jam mulai yang baru tidak boleh melewati batas akhir: kejadian terakhir akan hilang.
  const until = /^(\d{4}-\d{2}-\d{2}T)(\d{2}:\d{2}:\d{2})(.*)$/.exec(rule.until ?? "");
  if (until && until[2] >= from.slice(11) && until[2] < to.slice(11)) {
    out = { ...out, until: `${until[1]}${to.slice(11)}${until[3]}` };
  }
  return out;
}

/** Selisih hari antara dua tanggal "YYYY-MM-DD...". */
function dayDelta(from: string, to: string): number {
  return Math.round((Date.parse(`${to.slice(0, 10)}T00:00:00Z`) - Date.parse(`${from.slice(0, 10)}T00:00:00Z`)) / 86400000) || 0;
}

/** Kunci kejadian bergeser `days` hari dan ikut jam mulai yang baru. Kunci dengan jam lain hanya digeser harinya. */
function shiftKey(key: string, from: string, to: string, days: number): string {
  const time = key.slice(11) === from.slice(11) ? to.slice(11) : key.slice(11);
  const base = Date.parse(`${key.slice(0, 10)}T00:00:00Z`);
  const date = days && !Number.isNaN(base) ? new Date(base + days * 86400000).toISOString().slice(0, 10) : key.slice(0, 10);
  return `${date}T${time}`;
}

/** Tanggal seri dipindah padahal aturannya tidak bisa ditulis ulang Lettra: aturan dan awal seri bisa tidak cocok. */
export function dateMoveBlocked(series: Series | null, repeat: string, start: string): boolean {
  return !!series && series.rules.length > 0 && repeat === CUSTOM && !editableRule(series) && dayDelta(series.start, start) !== 0;
}

type SeriesInput = Pick<EventInput, "repeat" | "repeatCount" | "recurrence" | "rules" | "excluded" | "overrides">;

/** Bagian pengulangan dari `EventInput`. `series` null untuk acara baru. */
export function repeatInput(series: Series | null, form: { repeat: string; repeatCount: string; start: string }): SeriesInput {
  const count = form.repeat !== "none" && form.repeatCount.trim() ? Number(form.repeatCount) : null;
  if (!series) return { repeat: form.repeat, repeatCount: count };
  if (form.repeat !== repeatChoice(series)) {
    return { repeat: form.repeat, repeatCount: count, recurrence: "replace", excluded: [] };
  }

  let rules = series.rules;
  const rule = editableRule(series);
  const countChanged = rule !== null && countEditable(series, form.repeat) && form.repeatCount.trim() !== repeatCountText(series);
  const delta = dayDelta(series.start, form.start);
  // Hari kejadian ditentukan awal seri bila aturannya tanpa byDay, atau hari tunggalnya ikut pindah.
  let days = 0;
  if (rule) {
    let next = adjustRule(rule, series.start, form.start);
    const dayFollows = (rule.byDay ?? []).length === 0 || next.byDay !== rule.byDay;
    if (delta !== 0 && dayFollows) days = delta;
    // Tanggal pindah: aturan selalu dikirim, supaya bagian yang tidak disimpan Lettra (byMonthDay) tidak tertinggal.
    if (delta !== 0 && next === rule) next = { ...rule };
    if (countChanged) next = { ...next, count };
    if (next !== rule) rules = [next];
  }
  const timeMoved = days !== 0 || series.start.slice(11) !== form.start.slice(11);
  const out: SeriesInput = {
    // Aturan lengkap selalu ikut: acara yang masih di antrean dibuat ulang dari isian ini.
    repeat: rule ? rule.frequency : "none",
    // Jumlah yang tidak diubah boleh di luar batas form (misalnya 730 dari aplikasi lain).
    repeatCount: countChanged || (count !== null && count <= 500) ? count : null,
    recurrence: rules === series.rules ? "keep" : "adjust",
    rules,
    excluded: timeMoved ? series.excluded.map((k) => shiftKey(k, series.start, form.start, days)) : series.excluded,
  };
  const map = series.overrides;
  if (timeMoved && map && typeof map === "object" && Object.keys(map).length > 0) {
    out.overrides = Object.fromEntries(Object.entries(map).map(([k, v]) => [shiftKey(k, series.start, form.start, days), v]));
  }
  return out;
}

// ---------- teks aturan ----------

function dayName(code: string): string {
  const i = DAYS.indexOf(code);
  // 5 Januari 2026 adalah Senin.
  return i < 0 ? code : new Date(Date.UTC(2026, 0, 5 + i)).toLocaleDateString(locale(), { weekday: "long", timeZone: "UTC" });
}

function dayList(codes: string[], any: boolean): string {
  const sorted = DAYS.filter((d) => codes.includes(d));
  if (any && sorted.length === 7) return t("hari");
  if (sorted.join() === WORKDAYS) return t("hari kerja");
  if (sorted.join() === WEEKEND) return t("akhir pekan");
  const names = sorted.map(dayName);
  const last = names.pop() ?? "";
  if (names.length === 0) return last;
  return t(any ? "{a} atau {b}" : "{a} dan {b}", { a: names.join(", "), b: last });
}

function nthDay(nth: number, hari: string): string {
  switch (nth) {
    case -1: return t("{hari} terakhir", { hari });
    case 1: return t("{hari} pertama", { hari });
    case 2: return t("{hari} kedua", { hari });
    case 3: return t("{hari} ketiga", { hari });
    case 4: return t("{hari} keempat", { hari });
    default: return nth < 0 ? t("{hari} ke-{n} dari akhir", { hari, n: -nth }) : t("{hari} ke-{n}", { hari, n: nth });
  }
}

function every(frequency: string, n: number): string {
  switch (frequency) {
    case "daily": return n > 1 ? t("setiap {n} hari", { n }) : t("setiap hari");
    case "weekly": return n > 1 ? t("setiap {n} minggu", { n }) : t("setiap minggu");
    case "monthly": return n > 1 ? t("setiap {n} bulan", { n }) : t("setiap bulan");
    default: return n > 1 ? t("setiap {n} tahun", { n }) : t("setiap tahun");
  }
}

/** Aturan dalam kalimat, misalnya "Jumat terakhir setiap bulan". */
export function describeRule(rule: RepeatRule, start: string): string {
  const dasar = every(rule.frequency, rule.interval ?? 1);
  const days = rule.byDay ?? [];
  let aturan = dasar;
  if (days.length > 0 && rule.nth != null && (rule.frequency === "monthly" || rule.frequency === "yearly")) {
    const kapan = nthDay(rule.nth, dayList(days, true));
    aturan = rule.frequency === "monthly"
      ? t("{kapan} {dasar}", { kapan, dasar })
      : t("{kapan} bulan {bulan} {dasar}", {
        kapan, dasar,
        bulan: new Date(`${start.slice(0, 10)}T00:00:00Z`).toLocaleDateString(locale(), { month: "long", timeZone: "UTC" }),
      });
  } else if (days.length > 0) {
    aturan = t("{dasar} pada {hari}", { dasar, hari: dayList(days, false) });
  }
  const until = rule.until ? new Date(`${rule.until.slice(0, 10)}T00:00:00Z`) : null;
  if (!until || Number.isNaN(until.getTime())) return aturan;
  const tanggal = until.toLocaleDateString(locale(), { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });
  return t("{aturan} sampai {tanggal}", { aturan, tanggal });
}

/** Teks pilihan khusus, mengikuti awal seri yang sedang diisi di form. */
export function customText(s: Series, start: string): string {
  const rule = editableRule(s);
  const aturan = rule ? describeRule(adjustRule(rule, s.start, start), start) : t("aturan dari aplikasi lain");
  return t("Khusus: {aturan}", { aturan });
}

// ---------- waktu dinding ----------

/** Waktu lokal ditambah durasi ISO 8601, dihitung tanpa zona supaya tidak terpengaruh DST. Null bila tidak terbaca. */
export function addDuration(local: string, duration: string): string | null {
  const m = /^P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$/.exec(duration.trim().toUpperCase());
  const base = Date.parse(`${local}Z`);
  if (!m || Number.isNaN(base)) return null;
  const [w, d, h, min, s] = m.slice(1).map((x) => Number(x ?? 0));
  const ms = (((w * 7 + d) * 24 + h) * 60 + min) * 60000 + s * 1000;
  return ms > 0 ? new Date(base + ms).toISOString().slice(0, 19) : null;
}
