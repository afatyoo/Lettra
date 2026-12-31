import { expect, it, vi } from "vitest";
import { liveBackend } from "./backend";

const invoke = vi.hoisted(() => vi.fn(async () => ({})));
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));

it("label yang diklik di sidebar sampai ke Rust", async () => {
  await liveBackend("uji@lettra.test").snapshot({ mailbox: null, label: "proyek" }, 50);
  expect(invoke).toHaveBeenCalledWith("snapshot", { mailbox: null, starred: false, label: "proyek", limit: 50 });
});

it("aksi untuk lebih dari 500 email dikirim bertahap", async () => {
  invoke.mockClear();
  const ids = Array.from({ length: 1001 }, (_, i) => `e${i}`);
  await liveBackend("uji@lettra.test").actionBulk("move", ids, undefined, "arsip");
  const kirim = (invoke.mock.calls as unknown as [string, { ids: string[] }][]).map(([, a]) => a.ids);
  expect(kirim.map((x) => x.length)).toEqual([500, 500, 1]);
  expect(kirim.flat()).toEqual(ids);
});
