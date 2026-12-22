import { describe, expect, it } from "vitest";
import type { Task } from "../data/pim";
import { demoTasks, nextDue } from "../data/demoTasks";
import { dayText, duePatch, groupTasks, isOverdue, joinDue, listNames, localDate, moveItem, repeatValue, simpleRule, subtaskCounts, subtasksOf, tasksIn, topLevel, viewCounts } from "./taskLists";

const now = new Date(2026, 11, 20, 14, 30);
let n = 0;
const task = (over: Partial<Task>): Task => ({
  uid: `t${++n}`, id: "", title: "x", notes: "", due: null, start: null, timeZone: null, priority: "normal", status: "todo", percent: 0,
  completedAt: null, list: "", rule: null, alertMinutes: null, parent: null, order: 0, emailId: null, created: "2026-12-01T00:00:00Z", updated: "", ...over,
});
const uids = (x: Task[]) => x.map((y) => y.uid);

describe("tenggat", () => {
  it("terlambat menurut tanggal dan jam lokal, kecuali sudah selesai", () => {
    expect(isOverdue(task({ due: "2026-12-19" }), now)).toBe(true);
    expect(isOverdue(task({ due: "2026-12-20" }), now)).toBe(false);
    expect(isOverdue(task({ due: "2026-12-20T14:29:00" }), now)).toBe(true);
    expect(isOverdue(task({ due: "2026-12-20T14:30:00" }), now)).toBe(false);
    expect(isOverdue(task({ due: "2026-12-19", status: "done" }), now)).toBe(false);
    expect(isOverdue(task({}), now)).toBe(false);
  });

  it("tanggal tidak bergeser zona", () => {
    expect(dayText(localDate("2026-12-20"))).toBe("2026-12-20");
    expect(dayText(new Date(2026, 0, 1, 0, 5))).toBe("2026-01-01");
    expect(joinDue("2026-12-20", "09:05")).toBe("2026-12-20T09:05:00");
    expect(joinDue("", "09:05")).toBeNull();
  });

  it("zona hanya dengan jam, dan start dari klien lain tidak disentuh", () => {
    const x = task({ start: "2026-12-18", due: "2026-12-20" });
    expect(duePatch(x, "2026-12-20T10:00:00", "Asia/Jakarta")).toEqual({ due: "2026-12-20T10:00:00", timeZone: "Asia/Jakarta" });
    expect(duePatch(x, "0002-12-17", "Asia/Jakarta")).toEqual({ due: "0002-12-17", timeZone: null });
    expect(duePatch(task({ timeZone: "Asia/Tokyo" }), "2026-12-20T10:00:00", "Asia/Jakarta").timeZone).toBe("Asia/Tokyo");
  });
});

describe("daftar dan kelompok", () => {
  const data = [
    task({ uid: "telat", due: "2026-12-18", list: "Kerja" }),
    task({ uid: "kini", due: "2026-12-20" }),
    task({ uid: "kini-penting", due: "2026-12-20", priority: "high" }),
    task({ uid: "besok", due: "2026-12-21", list: "Kerja" }),
    task({ uid: "nanti", due: "2027-01-02" }),
    task({ uid: "bebas" }),
    task({ uid: "beres", status: "done", completedAt: new Date(2026, 11, 20, 8).toISOString(), list: "Rumah" }),
    task({ uid: "anak2", parent: "kini", order: 2 }),
    task({ uid: "anak1", parent: "kini", order: 1, status: "done" }),
    task({ uid: "yatim", parent: "hilang" }),
  ];

  it("subtugas tidak tampil sendiri, kecuali induknya hilang", () => {
    expect(uids(topLevel(data))).not.toContain("anak1");
    expect(uids(topLevel(data))).toContain("yatim");
    expect(uids(subtasksOf(data, "kini"))).toEqual(["anak1", "anak2"]);
    expect(subtaskCounts(data).get("kini")).toEqual({ done: 1, total: 2 });
  });

  it("induk berputar tidak membuat tugas hilang, cucu masuk ke induk teratas", () => {
    expect(topLevel([task({ uid: "a", parent: "b" }), task({ uid: "b", parent: "a" })])).toHaveLength(2);
    const deep = [task({ uid: "a" }), task({ uid: "b", parent: "a" }), task({ uid: "c", parent: "b" })];
    expect(uids(subtasksOf(deep, "a")).sort()).toEqual(["b", "c"]);
  });

  it("menyaring tiap tampilan", () => {
    expect(uids(tasksIn(data, { kind: "today" }, now).open)).toEqual(["telat", "kini-penting", "kini"]);
    expect(uids(tasksIn(data, { kind: "today" }, now).done)).toEqual(["beres"]);
    expect(uids(tasksIn(data, { kind: "upcoming" }, now).open)).toEqual(["besok", "nanti"]);
    expect(uids(tasksIn(data, { kind: "list", name: "Kerja" }, now).open)).toEqual(["telat", "besok"]);
    expect(uids(tasksIn(data, { kind: "done" }, now).done)).toEqual(["beres"]);
  });

  it("mengelompokkan dan menghitung", () => {
    const groups = groupTasks(tasksIn(data, { kind: "all" }, now).open, now);
    expect(groups.map((g) => [g.id, g.tasks.length])).toEqual([["overdue", 1], ["today", 2], ["tomorrow", 1], ["later", 1], ["none", 2]]);
    const c = viewCounts(data, now);
    expect([c.today, c.upcoming, c.all, c.done, c.lists.get("Kerja")]).toEqual([3, 2, 7, 1, 2]);
    expect(listNames(data, ["Baru", "Kerja"])).toEqual(["Baru", "Kerja", "Rumah"]);
  });

  it("memindah item", () => {
    expect(moveItem(["a", "b", "c"], "a", 2)).toEqual(["b", "c", "a"]);
    expect(moveItem(["a", "b", "c"], "c", 0)).toEqual(["c", "a", "b"]);
    expect(moveItem(["a"], "z", 0)).toEqual(["a"]);
  });
});

describe("pengulangan", () => {
  it("aturan yang tidak bisa digambarkan menjadi khusus", () => {
    expect(repeatValue(null, null)).toBe("none");
    expect(repeatValue(simpleRule("monthly"), null)).toBe("monthly");
    expect(repeatValue({ ...simpleRule("monthly"), byDay: ["fr"], nth: -1 }, null)).toBe("custom");
    expect(repeatValue({ ...simpleRule("daily"), interval: 2 }, null)).toBe("custom");
    expect(repeatValue({ ...simpleRule("daily"), count: 3 }, null)).toBe("custom");
    expect(repeatValue({ ...simpleRule("weekly"), byDay: ["SU"] }, "2026-12-20")).toBe("weekly");
    expect(repeatValue({ ...simpleRule("weekly"), byDay: ["MO"] }, "2026-12-20")).toBe("custom");
  });

  it("tenggat berikutnya", () => {
    expect(nextDue("2026-12-18", simpleRule("daily"), now)).toBe("2026-12-20");
    expect(nextDue("2026-12-31T08:00:00", simpleRule("monthly"), now)).toBe("2027-01-31T08:00:00");
    expect(nextDue("2027-01-31", simpleRule("monthly"), now)).toBe("2027-02-28");
    expect(nextDue("2026-12-20", { ...simpleRule("daily"), until: "2026-12-20" }, now)).toBeNull();
  });
});

describe("demoTasks", () => {
  it("menyelesaikan tugas berulang membuat berikutnya, menghapus induk menghapus anaknya", async () => {
    let calls = 0;
    const api = demoTasks(() => { calls += 1; }, false);
    const before = await api.tasks();
    await api.toggleTask("demo-tanaman", true);
    const after = await api.tasks();
    expect(after).toHaveLength(before.length + 1);
    expect(after.filter((x) => x.title === "Siram tanaman").map((x) => x.status).sort()).toEqual(["done", "todo"]);
    await api.deleteTask("demo-rapat");
    expect((await api.tasks()).some((x) => x.uid === "demo-rapat" || x.parent === "demo-rapat")).toBe(false);
    await api.renameTaskList("Rumah", "");
    expect((await api.tasks()).some((x) => x.list === "Rumah")).toBe(false);
    expect(calls).toBe(3);
  });

  it("simpan menggabungkan, dan judul kosong ditolak", async () => {
    const api = demoTasks(() => {}, true);
    const saved = await api.saveTask({ title: "Call Budi", list: "Work" });
    expect((await api.saveTask({ uid: saved.uid, title: "Call Budi now" })).list).toBe("Work");
    await expect(api.saveTask({ title: " " })).rejects.toThrow("Judul harus diisi");
  });
});
