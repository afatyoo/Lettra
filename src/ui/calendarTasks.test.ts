import { describe, expect, it } from "vitest";
import type { Task } from "../data/pim";
import { tasksByDay } from "./calendarTasks";

const task = (uid: string, due: string | null, over: Partial<Task> = {}): Task => ({
  uid, id: "", title: uid, notes: "", due, start: null, timeZone: null, priority: "normal", status: "todo", percent: 0, completedAt: null,
  list: "", rule: null, alertMinutes: null, parent: null, order: 0, emailId: null, created: "", updated: "", ...over,
});

describe("tasksByDay", () => {
  it("memakai tanggal lokal dari teks, termasuk subtugas, tanpa geser zona", () => {
    const map = tasksByDay([
      task("b", "2026-12-03T23:30:00"), task("a", "2026-12-03"), task("c", "2026-12-03T08:00:00", { status: "done" }),
      task("s", "2026-12-04", { parent: "a" }), task("x", null), task("y", "rusak"),
    ]);
    expect([...map.keys()].sort()).toEqual(["2026-12-03", "2026-12-04"]);
    expect(map.get("2026-12-03")!.map((t) => t.uid)).toEqual(["a", "b", "c"]);
    expect(map.get("2026-12-04")![0].uid).toBe("s");
  });
});
