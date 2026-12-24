import { describe, expect, it } from "vitest";
import type { Email } from "../data/backend";
import { mergeInbox, routed, joinId } from "../data/unified";
import { demoBackend } from "../data/backend";
import { chosenTime, quickTimes, returnTimes, rowTime } from "./snooze";

const at = (now: Date) => quickTimes(now).map((q) => [q.id, q.at.getMonth() + 1, q.at.getDate(), q.at.getHours(), q.at.getMinutes()]);
const mail = (id: string, receivedAt: string) => ({ id, receivedAt, threadId: id, mailboxIds: [] }) as unknown as Email;

describe("waktu tunda", () => {
  it("pilihan cepat memakai jam setempat", () => {
    // Kamis 24 Desember 2026.
    expect(at(new Date(2026, 11, 24, 10, 20))).toEqual([["nanti", 12, 24, 14, 0], ["besok", 12, 25, 8, 0], ["senin", 12, 28, 8, 0]]);
  });

  it("tanpa pilihan yang lewat hari atau kembar", () => {
    expect(at(new Date(2026, 11, 24, 22, 0)).map((x) => x[0])).toEqual(["besok", "senin"]);
    // Minggu: Senin sama dengan besok. Senin: minggu depan.
    expect(at(new Date(2026, 11, 27, 9, 0)).map((x) => x[0])).toEqual(["nanti", "besok"]);
    expect(at(new Date(2026, 11, 28, 7, 0)).at(-1)).toEqual(["senin", 1, 4, 8, 0]);
  });

  it("tanggal dan jam pilihan", () => {
    expect(chosenTime("2026-12-25", "")).toBeNull();
    expect(chosenTime("2026-12-25", "09:30")).toEqual(new Date(2026, 11, 25, 9, 30));
  });

  it("baris memakai jam kembali, kecuali ada balasan yang lebih baru", () => {
    const back = returnTimes([{ id: "a", until: "2026-12-24T01:00:00Z", returned: true }, { id: "b", until: "2027-01-01T01:00:00Z", returned: false }]);
    expect(rowTime([mail("a", "2026-12-01T00:00:00Z")], back)).toBe("2026-12-24T01:00:00Z");
    expect(rowTime([mail("b", "2026-12-02T00:00:00Z")], back)).toBe("2026-12-02T00:00:00Z");
    expect(rowTime([mail("r", "2026-12-24T02:00:00Z"), mail("a", "2026-12-01T00:00:00Z")], back)).toBe("2026-12-24T02:00:00Z");
  });

  it("email yang kembali tidak terpotong batas kotak masuk gabungan", () => {
    const part = { account: "a", folders: [], labels: [], outbox: [], emails: [mail("baru", "2026-12-20T00:00:00Z"), mail("lama", "2026-01-01T00:00:00Z")], snoozed: [{ id: "lama", until: "2026-12-24T01:00:00Z", returned: true }] };
    expect(mergeInbox([part], 1).map((m) => m.id)).toEqual(["lama"]);
  });

  it("satu akun gagal: akun lain dibatalkan", async () => {
    const base = demoBackend();
    const work = base.forAccount!("kerja@contoh.test");
    work.snooze = async () => { throw "Gagal"; };
    await expect(routed(base).snooze([joinId(base.account, "m1"), joinId("kerja@contoh.test", "m1")], new Date(Date.now() + 3600e3).toISOString())).rejects.toBe("Gagal");
    expect((await base.snapshot({ mailbox: null })).waiting).toEqual([]);
  });
});
