import { expect, it } from "vitest";
import { demoBackend, type EventInput } from "./backend";

const dasar: EventInput = { calendarId: "cal1", title: "Seri", description: "", location: "", start: "2026-12-01T09:00:00", timeZone: "Asia/Jakarta", duration: "PT1H", allDay: false, repeat: "weekly", repeatCount: 4 };

it("demo menyimpan aturan, pengecualian, dan overrides", async () => {
  const b = demoBackend();
  const rules = [{ frequency: "weekly", interval: 1, byDay: ["tu"] }];
  const overrides = { "2026-12-08T09:00:00": { excluded: true } };
  const { id } = await b.saveEvent({ ...dasar, rules, excluded: ["2026-12-08T09:00:00"], recurrence: "adjust", overrides });
  expect(await b.saveEvent({ ...dasar, id, title: "Baru", rules, excluded: ["2026-12-08T09:00:00"], recurrence: "keep" }))
    .toMatchObject({ title: "Baru", rules, excluded: ["2026-12-08T09:00:00"], overrides });
  const hari = (await b.calendarRange("2026-12-01T00:00:00Z", "2026-12-20T00:00:00Z")).filter((o) => o.eventId === id).map((o) => o.startUtc.slice(0, 10));
  expect(hari).toEqual(["2026-12-01", "2026-12-15"]);
  expect(await b.saveEvent({ ...dasar, id, repeat: "daily", repeatCount: 2, recurrence: "replace", excluded: [] }))
    .toMatchObject({ rules: [{ frequency: "daily", count: 2 }], excluded: [], overrides: null });
});
