import type { Task, TaskRule } from "../data/pim";

/** Fungsi murni untuk layar Tugas. Semua tanggal adalah teks waktu lokal, jadi tidak pernah lewat UTC. */

export type TaskView = { kind: "today" | "upcoming" | "all" | "done" } | { kind: "list"; name: string };
export type TaskGroup = { id: string; title: string; tasks: Task[] };

const two = (n: number) => String(n).padStart(2, "0");

/** "YYYY-MM-DD" menurut jam perangkat. */
export function dayText(d: Date): string {
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

export function addDays(d: Date, n: number): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + n);
}

export const datePart = (due: string | null) => (due ? due.slice(0, 10) : "");
/** "HH:MM", kosong kalau tanpa jam. */
export const timePart = (due: string | null) => (due && due.length > 10 ? due.slice(11, 16) : "");
export const joinDue = (date: string, time: string) => (!date ? null : time ? `${date}T${time}:00` : date);

/** Teks tanggal lokal menjadi Date lokal, tanpa geser zona. */
export function localDate(due: string): Date {
  const [y, m, d] = due.slice(0, 10).split("-").map(Number);
  const [h, i] = (timePart(due) || "00:00").split(":").map(Number);
  return new Date(y, m - 1, d, h, i);
}

export const isDone = (t: Task) => t.status === "done";

export function isOverdue(t: Task, now: Date): boolean {
  if (!t.due || isDone(t)) return false;
  const today = dayText(now);
  if (datePart(t.due) !== today) return datePart(t.due) < today;
  const time = timePart(t.due);
  return time !== "" && time < `${two(now.getHours())}:${two(now.getMinutes())}`;
}

/** Induk paling atas. Induk yang hilang atau berputar membuat tugas tampil sendiri, supaya tidak lenyap. */
export function rootUid(task: Task, byUid: Map<string, Task>): string {
  const seen = new Set<string>([task.uid]);
  let at = task;
  while (at.parent) {
    const up = byUid.get(at.parent);
    if (!up) break;
    if (seen.has(up.uid)) return task.uid;
    seen.add(up.uid);
    at = up;
  }
  return at.uid;
}

export const indexTasks = (tasks: Task[]) => new Map(tasks.map((x) => [x.uid, x]));

export function topLevel(tasks: Task[]): Task[] {
  const by = indexTasks(tasks);
  return tasks.filter((x) => rootUid(x, by) === x.uid);
}

export function subtasksOf(tasks: Task[], uid: string): Task[] {
  const by = indexTasks(tasks);
  return tasks.filter((x) => x.uid !== uid && rootUid(x, by) === uid)
    .sort((a, b) => a.order - b.order || a.created.localeCompare(b.created) || a.uid.localeCompare(b.uid));
}

export function subtaskCounts(tasks: Task[]): Map<string, { done: number; total: number }> {
  const by = indexTasks(tasks);
  const out = new Map<string, { done: number; total: number }>();
  for (const x of tasks) {
    const root = rootUid(x, by);
    if (root === x.uid) continue;
    const c = out.get(root) ?? { done: 0, total: 0 };
    c.total += 1;
    if (isDone(x)) c.done += 1;
    out.set(root, c);
  }
  return out;
}

const RANK = { high: 0, normal: 1, low: 2 };

/** Tenggat terdekat dulu (tanpa tenggat di akhir), lalu prioritas, urutan, dan waktu dibuat. */
export function compareTasks(a: Task, b: Task): number {
  if (a.due !== b.due) {
    if (!a.due) return 1;
    if (!b.due) return -1;
    return a.due < b.due ? -1 : 1;
  }
  return RANK[a.priority] - RANK[b.priority] || a.order - b.order
    || a.created.localeCompare(b.created) || a.uid.localeCompare(b.uid);
}

function matches(t: Task, view: TaskView, now: Date): boolean {
  const today = dayText(now);
  const day = datePart(t.due);
  switch (view.kind) {
    case "today":
      if (isDone(t)) return !!t.completedAt && dayText(new Date(t.completedAt)) === today;
      return day !== "" && day <= today;
    case "upcoming": return day > today;
    case "all": return true;
    case "done": return isDone(t);
    case "list": return t.list === view.name;
  }
}

/** Tugas utama di satu tampilan, dipisah yang belum dan yang sudah selesai. */
export function tasksIn(tasks: Task[], view: TaskView, now: Date): { open: Task[]; done: Task[] } {
  const hit = topLevel(tasks).filter((x) => matches(x, view, now));
  return {
    open: hit.filter((x) => !isDone(x)).sort(compareTasks),
    done: hit.filter(isDone).sort((a, b) => (b.completedAt ?? "").localeCompare(a.completedAt ?? "") || compareTasks(a, b)),
  };
}

/** Judul kelompok adalah kunci terjemahan. */
export function groupTasks(open: Task[], now: Date): TaskGroup[] {
  const today = dayText(now);
  const tomorrow = dayText(addDays(now, 1));
  const groups: TaskGroup[] = [
    { id: "overdue", title: "Terlambat", tasks: [] },
    { id: "today", title: "Hari ini", tasks: [] },
    { id: "tomorrow", title: "Besok", tasks: [] },
    { id: "later", title: "Mendatang", tasks: [] },
    { id: "none", title: "Tanpa tanggal", tasks: [] },
  ];
  for (const x of open) {
    const day = datePart(x.due);
    const at = !day ? 4 : isOverdue(x, now) ? 0 : day === today ? 1 : day === tomorrow ? 2 : 3;
    groups[at].tasks.push(x);
  }
  return groups.filter((g) => g.tasks.length > 0);
}

export function viewCounts(tasks: Task[], now: Date): { today: number; upcoming: number; all: number; done: number; lists: Map<string, number> } {
  const today = dayText(now);
  const out = { today: 0, upcoming: 0, all: 0, done: 0, lists: new Map<string, number>() };
  for (const x of topLevel(tasks)) {
    if (isDone(x)) { out.done += 1; continue; }
    out.all += 1;
    const day = datePart(x.due);
    if (day && day <= today) out.today += 1;
    if (day > today) out.upcoming += 1;
    if (x.list) out.lists.set(x.list, (out.lists.get(x.list) ?? 0) + 1);
  }
  return out;
}

/** Nama daftar dari tugas utama, ditambah daftar baru yang masih kosong. */
export function listNames(tasks: Task[], extra: string[] = []): string[] {
  return [...new Set([...topLevel(tasks).map((x) => x.list), ...extra])].filter(Boolean)
    .sort((a, b) => a.localeCompare(b));
}

export const SIMPLE_REPEATS = ["daily", "weekly", "monthly", "yearly"];
const DAYS = ["su", "mo", "tu", "we", "th", "fr", "sa"];

/** Nilai pilihan Ulangi. "custom" berarti aturannya tidak bisa digambarkan oleh pilihan itu. */
export function repeatValue(rule: TaskRule | null, due: string | null): string {
  if (!rule) return "none";
  // Mingguan pada hari yang sama dengan tenggatnya sama saja dengan mingguan biasa.
  const sameDay = rule.frequency === "weekly" && rule.byDay.length === 1 && !!due
    && rule.byDay[0].toLowerCase() === DAYS[localDate(due).getDay()];
  const simple = SIMPLE_REPEATS.includes(rule.frequency) && rule.interval <= 1 && !rule.count && !rule.until
    && !rule.nth && (rule.byDay.length === 0 || sameDay);
  return simple ? rule.frequency : "custom";
}

export function simpleRule(frequency: string): TaskRule {
  return { frequency, interval: 1, count: null, until: null, byDay: [], nth: null };
}

/** Perubahan saat tenggat diganti. Zona hanya ada kalau ada jamnya. `start` dari klien lain tidak disentuh. */
export function duePatch(task: Task, due: string | null, zone: string): Partial<Task> {
  const timed = timePart(due) !== "";
  return { due, timeZone: timed ? task.timeZone || zone : null };
}

/** Urutan uid setelah satu item dipindah ke posisi `to`. */
export function moveItem(uids: string[], uid: string, to: number): string[] {
  if (!uids.includes(uid)) return uids;
  const rest = uids.filter((x) => x !== uid);
  rest.splice(Math.max(0, Math.min(to, rest.length)), 0, uid);
  return rest;
}
