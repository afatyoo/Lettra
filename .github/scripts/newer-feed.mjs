// node newer-feed.mjs <latest.json baru> <berkas yang sedang dipakai>
// Keluar 0 bila versi baru sama atau lebih baru (atau belum ada berkas lama), 3 bila lebih lama.
import { existsSync, readFileSync } from "node:fs";

function parse(version) {
  const m = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+.*)?$/.exec(version);
  if (!m) throw new Error(`Versi tidak dikenal: ${version}`);
  return { core: m.slice(1, 4).map(Number), pre: m[4]?.split(".") ?? [] };
}

// Urutan semver: 0.2.0-beta.2 < 0.2.0-beta.10 < 0.2.0.
function compare(a, b) {
  const x = parse(a), y = parse(b);
  for (let i = 0; i < 3; i++) if (x.core[i] !== y.core[i]) return x.core[i] - y.core[i];
  if (!x.pre.length || !y.pre.length) return y.pre.length - x.pre.length;
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i], q = y.pre[i];
    if (p === undefined) return -1;
    if (q === undefined) return 1;
    if (p === q) continue;
    const pn = /^\d+$/.test(p), qn = /^\d+$/.test(q);
    if (pn && qn) return Number(p) - Number(q);
    if (pn !== qn) return pn ? -1 : 1;
    return p < q ? -1 : 1;
  }
  return 0;
}

const [next, current] = process.argv.slice(2);
const version = (file) => JSON.parse(readFileSync(file, "utf8")).version;
if (existsSync(current)) {
  const from = version(current), to = version(next);
  const ok = compare(to, from) >= 0;
  console.log(`${current}: ${from} -> ${ok ? to : `tetap, ${to} lebih lama`}`);
  process.exit(ok ? 0 : 3);
}
console.log(`${current}: baru, ${version(next)}`);
