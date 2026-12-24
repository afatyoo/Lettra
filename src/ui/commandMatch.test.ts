import { beforeEach, describe, expect, it } from "vitest";
import { loadRecent, rank, remember, score, type Command } from "./commandMatch";

const cmd = (id: string, label = id, more: Partial<Command> = {}): Command => ({ id, label, run: () => {}, ...more });
const ids = (list: Command[]) => list.map((c) => c.id);
beforeEach(() => localStorage.clear());

describe("score", () => {
  it("mengabaikan huruf besar, aksen, dan spasi berlebih", () => {
    expect(score({ label: "Éléments envoyés" }, "  ELEMENTS   envo ")).toBeGreaterThan(0);
    expect(score({ label: "Rapat" }, "rápat")).toBe(1000);
  });

  it("cocok dengan awal kata dalam urutan apa pun", () => {
    expect(score({ label: "Tandai belum dibaca" }, "bel dib")).toBeGreaterThan(score({ label: "Tandai belum dibaca" }, "dib bel"));
    expect(score({ label: "Tandai belum dibaca" }, "dib bel")).toBeGreaterThan(0);
  });

  it("cocok dengan huruf berurutan dari awal kata, bukan huruf acak", () => {
    expect(score({ label: "Kotak Masuk" }, "kmsk")).toBeGreaterThan(0);
    expect(score({ label: "Kotak Masuk" }, "kskm")).toBe(0);
    expect(score({ label: "Kotak Masuk" }, "tk")).toBe(0);
  });

  it("ikut mencari jenisnya, di bawah kecocokan nama", () => {
    expect(score({ label: "Proyek", hint: "Label" }, "label proy")).toBeGreaterThan(0);
    expect(score({ label: "Label proyek" }, "label")).toBeGreaterThan(score({ label: "Proyek", hint: "Label" }, "label"));
  });

  it("teks tanpa huruf atau angka tidak cocok dengan apa pun", () => {
    expect(score({ label: "Balas" }, "#")).toBe(0);
    expect(score({ label: "Balas" }, " ")).toBe(0);
  });
});

describe("rank", () => {
  it("yang paling cocok lebih dulu, pencarian email selalu paling bawah", () => {
    const list = [cmd("cari", "Cari", { fallback: true }), cmd("fuzzy", "Atur sinkron ip"), cmd("tengah", "Tandai arsip"), cmd("awal", "Arsipkan"), cmd("tepat", "Arsip"), cmd("lain", "Balas")];
    expect(ids(rank(list, "arsip", []))).toEqual(["tepat", "awal", "tengah", "fuzzy", "cari"]);
  });

  it("nilai sama: yang terakhir dipakai lebih dulu", () => {
    const list = [cmd("a", "Tema gelap"), cmd("b", "Tema terang")];
    expect(ids(rank(list, "tema", ["b"]))).toEqual(["b", "a"]);
  });

  it("kolom kosong: terakhir dipakai lebih dulu, perintah rinci disembunyikan sampai pernah dipakai", () => {
    const list = [cmd("a"), cmd("b"), cmd("c", "c", { deep: true }), cmd("d", "d", { deep: true }), cmd("cari", "cari", { fallback: true })];
    expect(ids(rank(list, "", ["d", "b", "hilang"]))).toEqual(["d", "b", "a"]);
  });
});

describe("terakhir dipakai", () => {
  it("menyimpan yang terbaru di depan tanpa ganda, paling banyak delapan", () => {
    for (let i = 0; i < 10; i++) remember(`x${i}`);
    remember("x5");
    expect(loadRecent()).toEqual(["x5", "x9", "x8", "x7", "x6", "x4", "x3", "x2"]);
  });

  it.each(["{", "null", "{\"a\":1}", "7", "[1,null,{}]"])("nilai rusak %s dianggap kosong", (v) => {
    localStorage.setItem("lettra.palette", v);
    expect(loadRecent()).toEqual([]);
    remember("a");
    expect(loadRecent()).toEqual(["a"]);
  });
});
