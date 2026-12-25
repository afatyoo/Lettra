import { locale, t } from "../i18n";
export function initials(name: string): string {
  const parts = name.trim().split(/\s+/);
  return ((parts[0]?.[0] ?? "") + (parts[1]?.[0] ?? "")).toUpperCase() || "?";
}

const COLORS = ["#d9e7fb", "#fde2d2", "#dcf3e4", "#efe1fb", "#fbe3ec", "#fff1c9"];
const INK = ["#174a91", "#8a3a10", "#1b6b3a", "#5a2a8a", "#8a2448", "#7a5a00"];

export function avatarColor(name: string): { background: string; color: string } {
  let h = 0;
  for (const c of name) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return { background: COLORS[h % COLORS.length], color: INK[h % INK.length] };
}

function dayDiff(d: Date, now = new Date()): number {
  const a = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const b = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  return Math.round((b - a) / 86400000);
}

export function groupLabel(iso: string): string {
  const diff = dayDiff(new Date(iso));
  if (diff === 0) return t("Hari ini");
  if (diff === 1) return t("Kemarin");
  if (diff < 7) return t("Minggu ini");
  return t("Lebih lama");
}

/** `grouped`: tampil di bawah judul "Kemarin", jadi harinya tidak perlu diulang. */
export function shortTime(iso: string, grouped = false): string {
  const d = new Date(iso);
  const diff = dayDiff(d);
  if (diff === 0 || (grouped && diff === 1)) return d.toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" });
  if (diff < 7) return d.toLocaleDateString(locale(), { weekday: "short", hour: "2-digit", minute: "2-digit" });
  return d.toLocaleDateString(locale(), { day: "numeric", month: "short" });
}

export function longTime(iso: string): string {
  return new Date(iso).toLocaleString(locale(), { weekday: "long", day: "numeric", month: "long", year: "numeric", hour: "2-digit", minute: "2-digit" });
}

/** Ukuran berkas dengan basis 1024 dan satu angka desimal. */
export function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = n;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${Math.round(value)} B` : `${value.toFixed(1)} ${units[unit]}`;
}
