import { describe, expect, it } from "vitest";
import { clear, prune, range, selectAll, toggle } from "./selection";

const daftar = ["a", "b", "c", "d"];

describe("selection", () => {
  it("toggle menambah lalu membuang", () => {
    const satu = toggle(clear(), "b");
    expect([...satu.ids]).toEqual(["b"]);
    expect(satu.anchor).toBe("b");
    const dua = toggle(satu, "b");
    expect([...dua.ids]).toEqual([]);
  });

  it("range ke depan ikut anchor dan tujuan", () => {
    const mulai = toggle(clear(), "b");
    const hasil = range(mulai, daftar, "d");
    expect([...hasil.ids].sort()).toEqual(["b", "c", "d"]);
    expect(hasil.anchor).toBe("b");
  });

  it("range ke belakang tetap urut daftar", () => {
    const mulai = toggle(clear(), "d");
    const hasil = range(mulai, daftar, "b");
    expect([...hasil.ids].sort()).toEqual(["b", "c", "d"]);
  });

  it("range tanpa anchor memakai tujuan", () => {
    const hasil = range(clear(), daftar, "c");
    expect([...hasil.ids]).toEqual(["c"]);
  });

  it("selectAll dan prune", () => {
    const semua = selectAll(daftar);
    expect(semua.ids.size).toBe(4);
    expect(semua.anchor).toBe("a");
    const sisa = prune(semua, ["b", "d"]);
    expect([...sisa.ids].sort()).toEqual(["b", "d"]);
    expect(sisa.anchor).toBeNull();
  });
});
