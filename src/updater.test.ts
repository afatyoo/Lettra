import { beforeEach, describe, expect, it, vi } from "vitest";
import { BETA_CHANGED, checkForUpdate, dueForCheck, followsBeta, inDesktopApp, setFollowsBeta, updatesFromRepo } from "./updater";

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
  it("hanya yang memilih yang membaca daftar versi beta", async () => {
    const asked: unknown[] = [];
    const changed = vi.fn();
    window.addEventListener(BETA_CHANGED, changed);
    vi.stubGlobal("__TAURI_INTERNALS__", { invoke: async (cmd: string, args: { beta?: boolean }) => {
      if (cmd === "updates_from_repo") return false;
      asked.push([cmd, args.beta]);
      return args.beta ? { rid: 1, currentVersion: "0.1.2", version: "0.2.0-beta.1", rawJson: {} } : null;
    } });
    try {
      expect(followsBeta()).toBe(false);
      await expect(checkForUpdate()).resolves.toBeNull();
      setFollowsBeta(true);
      expect((await checkForUpdate())?.version).toBe("0.2.0-beta.1");
      setFollowsBeta(false);
      await expect(checkForUpdate()).resolves.toBeNull();
      expect(asked).toEqual([["check_update", false], ["check_update", true], ["check_update", false]]);
      expect(changed).toHaveBeenCalledTimes(2);
    } finally { vi.unstubAllGlobals(); window.removeEventListener(BETA_CHANGED, changed); }
  });
  it("pilihan berubah selagi memeriksa: hasil lama dibuang", async () => {
    setFollowsBeta(true);
    vi.stubGlobal("__TAURI_INTERNALS__", { invoke: async (cmd: string) => {
      if (cmd === "updates_from_repo") return false;
      setFollowsBeta(false);
      return { rid: 1, currentVersion: "0.1.2", version: "0.2.0-beta.1", rawJson: {} };
    } });
    try { await expect(checkForUpdate()).resolves.toBeNull(); } finally { vi.unstubAllGlobals(); }
  });
});
