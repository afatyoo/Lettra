import { locale } from "../i18n";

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
