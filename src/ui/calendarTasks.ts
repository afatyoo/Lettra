import type { Task } from "../data/pim";

/** Tugas bertenggat per tanggal lokal "YYYY-MM-DD". Tanggal dibaca dari teksnya, tanpa geser UTC. */
export function tasksByDay(tasks: Task[]): Map<string, Task[]> {
  const map = new Map<string, Task[]>();
  for (const x of tasks) {
    const day = x.due?.slice(0, 10);
    if (!day || !/^\d{4}-\d{2}-\d{2}$/.test(day)) continue;
    map.set(day, [...(map.get(day) ?? []), x]);
  }
  // Yang belum selesai dulu, lalu menurut jam (tanpa jam di depan), lalu judul.
  const key = (x: Task) => `${x.status === "done" ? 1 : 0}${x.due!.slice(11) || "00"}${x.title.toLowerCase()}`;
  for (const list of map.values()) list.sort((a, b) => key(a).localeCompare(key(b)));
  return map;
}
