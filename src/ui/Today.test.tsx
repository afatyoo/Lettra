import { expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Today } from "./Today";

const props = { hint: "Pilih email", refresh: 0, inbox: "inbox", unread: 0, onEmail: vi.fn(), onEvent: vi.fn(), onTask: vi.fn() };

it("bagian yang gagal dimuat tidak menghilangkan bagian lain", async () => {
  const backend = { ...demoBackend(), calendarRange: vi.fn(async () => { throw "gagal"; }) };
  render(<Today {...props} backend={backend} calendar />);
  expect(await screen.findByRole("region", { name: "Tugas hari ini" })).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Acara hari ini" })).toBeNull();
});

it("akun tanpa kalender tidak ditanyai acara, dan tugas bisa dibuka", async () => {
  const backend = demoBackend();
  const range = vi.spyOn(backend, "calendarRange");
  render(<Today {...props} backend={backend} calendar={false} />);
  const block = await screen.findByRole("region", { name: "Tugas hari ini" });
  fireEvent.click(block.querySelector("button")!);
  expect(props.onTask).toHaveBeenCalled();
  expect(range).not.toHaveBeenCalled();
});
