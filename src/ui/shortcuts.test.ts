import { describe, expect, it } from "vitest";
import { shortcutAction } from "./shortcuts";

describe("shortcutAction", () => {
  it("j dan k membuka email berikut dan sebelumnya", () => {
    expect(shortcutAction("j", false)).toEqual({ kind: "open", delta: 1 });
    expect(shortcutAction("ArrowDown", false)).toEqual({ kind: "open", delta: 1 });
    expect(shortcutAction("k", false)).toEqual({ kind: "open", delta: -1 });
  });

  it("x memilih, # dan Delete menghapus", () => {
    expect(shortcutAction("x", false)).toEqual({ kind: "toggle" });
    expect(shortcutAction("#", false)).toEqual({ kind: "trash" });
    expect(shortcutAction("Delete", false)).toEqual({ kind: "trash" });
  });

  it("e arsip, r balas, a balas semua, f teruskan", () => {
    expect(shortcutAction("e", false)).toEqual({ kind: "archive" });
    expect(shortcutAction("r", false)).toEqual({ kind: "reply", all: false });
    expect(shortcutAction("a", false)).toEqual({ kind: "reply", all: true });
    expect(shortcutAction("f", false)).toEqual({ kind: "forward" });
  });

  it("s bintang, u belum dibaca, ? pintasan", () => {
    expect(shortcutAction("s", false)).toEqual({ kind: "star" });
    expect(shortcutAction("u", false)).toEqual({ kind: "unread" });
    expect(shortcutAction("?", false)).toEqual({ kind: "shortcuts" });
  });

  it("z menunda", () => {
    expect(shortcutAction("z", false)).toEqual({ kind: "snooze" });
  });

  it("g lalu i menuju kotak masuk, tombol lain diabaikan", () => {
    expect(shortcutAction("i", true)).toEqual({ kind: "inbox" });
    expect(shortcutAction("j", true)).toEqual({ kind: "none" });
  });

  it("tombol lain tidak melakukan apa pun", () => {
    expect(shortcutAction("q", false)).toEqual({ kind: "none" });
  });
});
