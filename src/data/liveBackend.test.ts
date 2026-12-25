import { expect, it, vi } from "vitest";
import { liveBackend } from "./backend";

const invoke = vi.hoisted(() => vi.fn(async () => ({})));
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));

it("label yang diklik di sidebar sampai ke Rust", async () => {
  await liveBackend("uji@lettra.test").snapshot({ mailbox: null, label: "proyek" }, 50);
  expect(invoke).toHaveBeenCalledWith("snapshot", { mailbox: null, starred: false, label: "proyek", limit: 50 });
});
