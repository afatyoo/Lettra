import { describe, expect, it, vi } from "vitest";
import { demoBackend, type Backend } from "./backend";
import { joinId, mergeInbox, routed, splitId, tagPart } from "./unified";

const WORK = "kerja@contoh.test";

describe("kotak masuk gabungan", () => {
  it("id akun bisa dipecah lagi, id biasa tetap milik akun yang dipilih", () => {
    expect(splitId(joinId("a@b.test", "i1.2.INBOX"))).toEqual({ account: "a@b.test", id: "i1.2.INBOX" });
    expect(splitId("m1")).toEqual({ account: null, id: "m1" });
  });

  it("menggabungkan semua akun, terbaru dulu, tanpa id yang bentrok", async () => {
    const parts = (await demoBackend().unified!(500)).map(tagPart);
    const list = mergeInbox(parts, 500);
    expect(new Set(list.map((m) => m.id)).size).toBe(list.length);
    expect(new Set(list.map((m) => splitId(m.id).account))).toEqual(new Set(["uji@lettra.test", WORK]));
    expect(list.map((m) => m.receivedAt)).toEqual([...list.map((m) => m.receivedAt)].sort().reverse());
    expect(mergeInbox(parts, 3)).toHaveLength(3);
  });

  it("tindakan sampai ke akun pemilik dengan id aslinya", async () => {
    const base = demoBackend();
    const work = { ...demoBackend(WORK), actionBulk: vi.fn(async () => {}) } as unknown as Backend;
    const own = vi.spyOn(base, "actionBulk").mockResolvedValue();
    base.forAccount = () => work;
    await routed(base).actionBulk("seen", [joinId(WORK, "m1"), "m1", joinId(base.account, "m2")], true);
    expect(work.actionBulk).toHaveBeenCalledWith("seen", ["m1"], true, undefined);
    expect(own.mock.calls.map((c) => c[1])).toEqual([["m1"], ["m2"]]);
  });

  it("menolak memindahkan email ke folder akun lain tanpa memindahkan sebagian", async () => {
    const base = demoBackend();
    const own = vi.spyOn(base, "actionBulk");
    await expect(routed(base).actionBulk("move", ["m1", joinId(WORK, "m1")], undefined, "trash")).rejects.toBe("Email tidak bisa dipindah ke akun lain");
    expect(own).not.toHaveBeenCalled();
  });
});
