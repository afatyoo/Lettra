import type { Email, Snoozed } from "../data/backend";
import { locale, t } from "../i18n";

export type Quick = { id: string; label: string; at: Date };

/** Pilihan cepat dalam jam setempat. Yang tidak masuk akal lagi hari itu tidak ditawarkan. */
export function quickTimes(now = new Date()): Quick[] {
  const day = (add: number, hour: number) => new Date(now.getFullYear(), now.getMonth(), now.getDate() + add, hour);
  // Tiga jam lagi, dibulatkan ke atas.
  const later = new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours() + (now.getMinutes() ? 4 : 3));
  const toMonday = (8 - now.getDay()) % 7 || 7;
  return [
    ...(later.getDate() === now.getDate() ? [{ id: "nanti", label: t("Nanti hari ini"), at: later }] : []),
    { id: "besok", label: t("Besok pagi"), at: day(1, 8) },
    // Hari Minggu, Senin sama dengan besok.
    ...(toMonday > 1 ? [{ id: "senin", label: t("Senin pagi"), at: day(toMonday, 8) }] : []),
  ];
}

/** Waktu dari isian tanggal dan jam setempat; `null` bila belum lengkap. */
export function chosenTime(date: string, time: string): Date | null {
  const at = new Date(`${date}T${time}`);
  return date && time && !Number.isNaN(at.getTime()) ? at : null;
}

export const whenText = (at: string | Date) =>
  new Date(at).toLocaleString(locale(), { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });

/** Jam kembali tiap email yang sudah selesai ditunda. */
export const returnTimes = (list: Snoozed[] = []) => new Map(list.filter((s) => s.returned).map((s) => [s.id, s.until]));

/**
 * Waktu satu baris di Kotak Masuk. Email yang kembali dari tunda memakai jam kembalinya, bukan jam diterima,
 * supaya muncul di atas. Balasan yang datang sesudah itu tetap lebih baru.
 */
export function rowTime(group: Email[], returned: Map<string, string>): string {
  return group.reduce((max, m) => {
    const back = returned.get(m.id) ?? "";
    // Bentuk waktunya bisa berbeda (dengan atau tanpa milidetik), jadi dibandingkan sebagai angka.
    return back && Date.parse(back) > Date.parse(max) ? back : max;
  }, group[0].receivedAt);
}
