import type { Task, TaskInput, TaskRule, TasksApi } from "./pim";
import { addDays, dayText, localDate, timePart } from "../ui/taskLists";

/** Tenggat berikutnya yang belum lewat, atau null kalau pengulangannya sudah habis. */
export function nextDue(due: string, rule: TaskRule, now: Date): string | null {
  const step = Math.max(1, rule.interval);
  const from = localDate(due);
  const time = timePart(due);
  for (let i = 1; i < 5000; i += 1) {
    if (rule.count !== null && i >= rule.count) return null;
    const n = i * step;
    let d: Date;
    if (rule.frequency === "daily") d = addDays(from, n);
    else if (rule.frequency === "weekly") d = addDays(from, n * 7);
    else {
      const months = rule.frequency === "yearly" ? n * 12 : n;
      const last = new Date(from.getFullYear(), from.getMonth() + months + 1, 0);
      d = new Date(last.getFullYear(), last.getMonth(), Math.min(from.getDate(), last.getDate()));
    }
    const day = dayText(d);
    if (rule.until && day > rule.until.slice(0, 10)) return null;
    if (day >= dayText(now)) return time ? `${day}T${time}:00` : day;
  }
  return null;
}

/** Tugas contoh di memori untuk mode demo. */
export function demoTasks(changed: () => void, en: boolean): TasksApi {
  const now = new Date();
  const day = (n: number) => dayText(addDays(now, n));
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const s = (id: string, english: string) => (en ? english : id);
  let seq = 0;

  function make(input: TaskInput): Task {
    seq += 1;
    const stamp = new Date(now.getTime() + seq).toISOString();
    return {
      id: `demo-task-${seq}`, notes: "", due: null, start: null, timeZone: input.due && timePart(input.due) ? zone : null,
      priority: "normal", status: "todo", percent: 0, completedAt: null, list: "", rule: null, alertMinutes: null,
      parent: null, order: 0, emailId: null, created: stamp, updated: stamp,
      ...input, uid: input.uid || `demo-tugas-${seq}`,
    };
  }

  const work = s("Kerja", "Work");
  const home = s("Rumah", "Home");
  const rule = (frequency: string): TaskRule => ({ frequency, interval: 1, count: null, until: null, byDay: [], nth: null });

  let data: Task[] = [
    make({ uid: "demo-penawaran", title: s("Kirim revisi penawaran ke PT Contoh", "Send the revised quote to PT Contoh"), due: day(-2), priority: "high", list: work,
      notes: s("Harga lisensi sudah disetujui, tinggal perbarui biaya pelatihan.", "Licence price is approved, only the training cost needs an update."), emailId: "penawaran-0412@contoh.test" }),
    make({ title: s("Perpanjang domain contoh.test", "Renew the contoh.test domain"), due: day(-1), list: work }),
    make({ uid: "demo-rapat", title: s("Siapkan bahan rapat tim", "Prepare for the team meeting"), due: `${day(0)}T16:00:00`, list: work, alertMinutes: 60 }),
    make({ title: s("Kumpulkan angka penjualan", "Collect the sales figures"), parent: "demo-rapat", list: work, order: 0, status: "done", percent: 100, completedAt: now.toISOString() }),
    make({ title: s("Buat tiga slide ringkasan", "Make three summary slides"), parent: "demo-rapat", list: work, order: 1 }),
    make({ title: s("Bagikan agenda", "Share the agenda"), parent: "demo-rapat", list: work, order: 2 }),
    make({ uid: "demo-tanaman", title: s("Siram tanaman", "Water the plants"), due: day(0), list: home, rule: rule("daily") }),
    make({ title: s("Laporan mingguan", "Weekly report"), due: `${day(1)}T10:00:00`, list: work, rule: rule("weekly"), alertMinutes: 10 }),
    make({ title: s("Bayar listrik", "Pay the electricity bill"), due: day(5), list: home, rule: rule("monthly"), alertMinutes: 1440, priority: "high" }),
    make({ title: s("Pesan tiket kereta ke Bandung", "Book train tickets to Bandung"), due: day(9) }),
    make({ title: s("Baca dokumentasi JMAP Calendars", "Read the JMAP Calendars docs"), priority: "low" }),
    make({ title: s("Servis AC ruang tamu", "Service the living room AC"), list: home }),
    make({ title: s("Balas email Sari", "Reply to Sari"), due: day(-1), list: work, status: "done", percent: 100, completedAt: now.toISOString() }),
    make({ title: s("Beli kado ulang tahun", "Buy a birthday present"), due: day(-4), list: home, status: "done", percent: 100, completedAt: addDays(now, -4).toISOString() }),
  ];

  const copy = <T,>(x: T): T => structuredClone(x);
  const find = (uid: string) => {
    const hit = data.find((x) => x.uid === uid);
    if (!hit) throw new Error("Tugas tidak ditemukan");
    return hit;
  };

  return {
    async tasks() { return copy(data); },
    async saveTask(input) {
      const title = input.title.trim();
      if (!title) throw new Error("Judul harus diisi");
      const old = input.uid ? data.find((x) => x.uid === input.uid) : undefined;
      const saved = old
        ? { ...old, ...copy(input), title, uid: old.uid, updated: new Date().toISOString() }
        : make({ ...copy(input), title });
      data = old ? data.map((x) => (x.uid === old.uid ? saved : x)) : [...data, saved];
      changed();
      return copy(saved);
    },
    async deleteTask(uid) {
      data = data.filter((x) => x.uid !== uid && x.parent !== uid);
      changed();
    },
    async toggleTask(uid, done) {
      const task = find(uid);
      if ((task.status === "done") === done) return;
      data = data.map((x) => (x.uid === uid
        ? { ...x, status: done ? "done" : "todo", percent: done ? 100 : 0, completedAt: done ? new Date().toISOString() : null }
        : x));
      const due = done && task.rule && task.due ? nextDue(task.due, task.rule, new Date()) : null;
      if (due) {
        const { uid: _uid, id: _id, created: _created, updated: _updated, ...rest } = copy(task);
        data = [...data, make({ ...rest, due, start: null, status: "todo", percent: 0, completedAt: null })];
      }
      changed();
    },
    async renameTaskList(from, to) {
      data = data.map((x) => (x.list === from ? { ...x, list: to } : x));
      changed();
    },
  };
}
