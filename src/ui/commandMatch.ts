/** Pencocokan dan urutan perintah di palet. Tanpa React, supaya mudah diuji. */

export type Command = {
  id: string;
  label: string;
  /** Jenis atau tempatnya, tampil redup di kanan dan ikut dicari. */
  hint?: string;
  /** Pintasan yang sudah ada untuk aksi ini. */
  keys?: string;
  /** Hanya tampil setelah ada yang diketik, supaya daftar awal tetap pendek. */
  deep?: boolean;
  /** Selalu cocok dan selalu paling bawah (mencari teks yang diketik); tidak dicatat sebagai terakhir dipakai. */
  fallback?: boolean;
  run: () => void;
};

const RECENT_KEY = "lettra.palette";
const RECENT_MAX = 8;

export const normalize = (s: string) => s.toLowerCase().normalize("NFKD").replace(/\p{M}/gu, "").replace(/\s+/g, " ").trim();
const words = (s: string) => s.split(/[^\p{L}\p{N}]+/u).filter(Boolean);

/** Tiap kata yang diketik adalah awal sebuah kata di teks. 2 bila urutannya sama, 1 bila tidak, 0 bila tidak cocok. */
function wordStarts(text: string, query: string): 0 | 1 | 2 {
  const have = words(text);
  const want = words(query);
  if (!want.length || !want.every((q) => have.some((w) => w.startsWith(q)))) return 0;
  let at = 0;
  for (const q of want) {
    while (at < have.length && !have[at].startsWith(q)) at++;
    if (at++ >= have.length) return 1;
  }
  return 2;
}

/** Huruf-hurufnya ada berurutan, dimulai dari awal sebuah kata. Makin rapat makin tinggi (0 sampai 1). */
function inOrder(text: string, query: string): number {
  const q = query.replace(/ /g, "");
  if (q.length < 2) return 0;
  let best = 0;
  for (let start = 0; start < text.length; start++) {
    if (text[start] !== q[0] || (start > 0 && /[\p{L}\p{N}]/u.test(text[start - 1]))) continue;
    let at = start;
    let n = 1;
    while (n < q.length && (at = text.indexOf(q[n], at + 1)) >= 0) n++;
    if (n === q.length) best = Math.max(best, q.length / (at - start + 1));
  }
  return best;
}

/** Nilai kecocokan; 0 berarti tidak cocok. */
export function score(command: Pick<Command, "label" | "hint">, query: string): number {
  const q = normalize(query);
  if (!q) return 0;
  const label = normalize(command.label);
  if (label === q) return 1000;
  if (label.startsWith(q)) return 900;
  const starts = wordStarts(label, q);
  if (starts) return starts === 2 ? 800 : 700;
  if (label.includes(q)) return 500;
  if (command.hint && wordStarts(`${label} ${normalize(command.hint)}`, q)) return 400;
  const near = inOrder(label, q);
  return near ? 100 + near * 100 : 0;
}

/** Perintah yang ditampilkan, yang paling cocok lebih dulu. Kolom kosong: yang terakhir dipakai lebih dulu. */
export function rank(commands: Command[], query: string, recent: string[]): Command[] {
  const used = (c: Command) => { const i = recent.indexOf(c.id); return i < 0 ? recent.length : i; };
  if (!normalize(query)) {
    return commands.filter((c) => !c.fallback && (!c.deep || recent.includes(c.id))).sort((a, b) => used(a) - used(b));
  }
  const hits = commands.filter((c) => !c.fallback).map((c) => ({ c, n: score(c, query) })).filter((x) => x.n > 0);
  hits.sort((a, b) => b.n - a.n || used(a.c) - used(b.c));
  return [...hits.map((x) => x.c), ...commands.filter((c) => c.fallback)];
}

export function loadRecent(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string").slice(0, RECENT_MAX) : [];
  } catch { return []; }
}

export function remember(id: string): void {
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify([id, ...loadRecent().filter((x) => x !== id)].slice(0, RECENT_MAX)));
  } catch { /* penyimpanan penuh atau tidak tersedia */ }
}
