import { locale } from "../i18n";
import { toDateInput } from "./calendarGrid";

/** Pilihan cepat jam 08.00 waktu setempat. Hari Minggu "besok" dan "Senin" sama, jadi cukup satu. */
export function quickTimes(now = new Date()): { id: "tomorrow" | "monday"; at: Date }[] {
  const morning = (days: number) => new Date(now.getFullYear(), now.getMonth(), now.getDate() + days, 8);
  const toMonday = (8 - now.getDay()) % 7 || 7;
  return [{ id: "tomorrow", at: morning(1) }, ...(toMonday > 1 ? [{ id: "monday" as const, at: morning(toMonday) }] : [])];
}

/** Gabungan input tanggal dan jam (waktu setempat). null bila belum lengkap. */
export function pickedTime(date: string, time: string): Date | null {
  const at = new Date(`${date}T${time}`);
  return date && time && !Number.isNaN(at.getTime()) ? at : null;
}

export function scheduleLabel(iso: string): string {
  return new Date(iso).toLocaleString(locale(), { weekday: "short", day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });
}

/** Batas satu hari waktu setempat (YYYY-MM-DD) dalam UTC: awal harinya, atau detik terakhirnya. */
export function dayToUtc(day: string, end: boolean): string | null {
  const at = new Date(`${day}T${end ? "23:59:59" : "00:00:00"}`);
  return day && !Number.isNaN(at.getTime()) ? `${at.toISOString().slice(0, 19)}Z` : null;
}

/** Kebalikan `dayToUtc`. Batas tepat di awal atau akhir hari UTC berasal dari versi lama, yang menulis harinya apa adanya. */
export function utcToDay(iso: string | null, end: boolean): string {
  if (!iso) return "";
  if (iso.endsWith(end ? "T23:59:59Z" : "T00:00:00Z")) return iso.slice(0, 10);
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso.slice(0, 10);
  // Selesai tepat tengah malam berarti hari sebelumnya yang terakhir.
  if (end && at.getHours() + at.getMinutes() + at.getSeconds() === 0) at.setSeconds(-1);
  return toDateInput(at);
}
