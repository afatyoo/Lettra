import { beforeEach, describe, expect, it, vi } from "vitest";
import { checkForUpdate, dueForCheck, inDesktopApp, updatesFromRepo } from "./updater";

describe("pembaruan otomatis", () => {
  beforeEach(() => localStorage.removeItem("lettra.updateCheckedAt"));
  it("cek pertama selalu jalan, lalu menunggu 12 jam", () => {
    expect(dueForCheck(1_000)).toBe(true);
    localStorage.setItem("lettra.updateCheckedAt", "1000");
    expect(dueForCheck(1_000 + 60_000)).toBe(false);
    expect(dueForCheck(1_000 + 12 * 60 * 60 * 1000)).toBe(true);
  });
  it("di luar aplikasi desktop tidak memeriksa apa pun", async () => {
    expect(inDesktopApp()).toBe(false);
    await expect(checkForUpdate()).resolves.toBeNull();
  });
  it("dipasang dari repo Linux: tidak memeriksa sendiri", async () => {
    const invoke = vi.fn(async () => true);
    vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
    try {
      await expect(updatesFromRepo()).resolves.toBe(true);
      await expect(checkForUpdate()).resolves.toBeNull();
      expect(invoke.mock.calls.every((c) => (c as unknown[])[0] === "updates_from_repo")).toBe(true);
    } finally { vi.unstubAllGlobals(); }
  });
});
