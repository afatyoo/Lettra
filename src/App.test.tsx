import { afterEach, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import App from "./App";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", async (asli) => ({ ...(await asli<object>()), isTauri: () => true, invoke }));
vi.mock("./ui/Mailbox", () => ({ Mailbox: (p: { initialNotice?: string }) => <p>{`kotak: ${p.initialNotice ?? ""}`}</p> }));
afterEach(() => invoke.mockReset());

it("akun lain yang gagal dibuka diberitahukan, akun yang sehat tetap terbuka", async () => {
  invoke.mockImplementation(async (cmd: string) => (cmd === "restore" ? { email: "b@contoh.test", server: "https://contoh.test", problem: "Akun a@contoh.test tidak bisa dibuka: database rusak" } : {}));
  render(<App />);
  expect(await screen.findByText("kotak: Akun a@contoh.test tidak bisa dibuka: database rusak", {}, { timeout: 3000 })).toBeTruthy();
});
