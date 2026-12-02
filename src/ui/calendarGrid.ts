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
  return `${MONTHS[date.getMonth()]} ${date.getFullYear()}`;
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
