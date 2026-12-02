import { describe, expect, it } from "vitest";
import { planOpenEmail } from "./openEmail";

describe("planOpenEmail", () => {
  it("memilih kalau email sudah ada di daftar", () => {
    expect(planOpenEmail(["a", "b"], { id: "b", mailboxId: "inbox" })).toEqual({ action: "select" });
  });

  it("pindah folder kalau belum ada", () => {
    expect(planOpenEmail(["a"], { id: "z", mailboxId: "arsip" })).toEqual({ action: "switch", mailbox: "arsip" });
  });

  it("daftar kosong tetap pindah folder", () => {
    expect(planOpenEmail([], { id: "z", mailboxId: "inbox" })).toEqual({ action: "switch", mailbox: "inbox" });
  });
});
