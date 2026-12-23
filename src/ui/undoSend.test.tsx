import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Mailbox } from "./Mailbox";

const dialog = () => screen.findByRole("dialog", { name: "Email baru" });

async function kirim(subject: string) {
  fireEvent.keyDown(document.body, { key: "n", metaKey: true });
  const d = await dialog();
  fireEvent.change(within(d).getByLabelText("Kepada"), { target: { value: "budi@contoh.test" } });
  fireEvent.change(within(d).getByLabelText("Subjek"), { target: { value: subject } });
  fireEvent.click(within(d).getByRole("button", { name: /^Kirim/ }));
  const toast = (await screen.findByText(`Mengirim: ${subject}`)).closest(".toast") as HTMLElement;
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Email baru" })).toBeNull());
  return toast;
}

async function buka() {
  const backend = demoBackend();
  render(<Mailbox backend={backend} onAccount={() => {}} />);
  await screen.findByText("Penawaran proyek migrasi email");
  return backend;
}
const antrean = async (b: ReturnType<typeof demoBackend>) => (await b.snapshot({ mailbox: null }, 10)).outbox.map((o) => [o.subject, o.error]);

describe("Urungkan kirim", () => {
  beforeEach(() => localStorage.clear());

  it("dua email berurutan: yang batal hanya yang tombolnya ditekan", async () => {
    const backend = await buka();
    const satu = await kirim("Satu");
    await kirim("Dua");
    fireEvent.click(within(satu).getByRole("button", { name: "Urungkan" }));
    const d = await dialog();
    expect((within(d).getByLabelText("Subjek") as HTMLInputElement).value).toBe("Satu");
    expect((within(d).getByLabelText("Kepada") as HTMLInputElement).value).toBe("budi@contoh.test");
    await waitFor(async () => expect(await antrean(backend)).toEqual([["Dua", null]]));
    expect(screen.queryByText("Mengirim: Satu")).toBeNull();
    expect(screen.getByText("Mengirim: Dua")).toBeTruthy();
  });

  it("jendela tulis sedang dipakai: emailnya menunggu di Kotak Keluar", async () => {
    const backend = await buka();
    const toast = await kirim("Satu");
    fireEvent.keyDown(document.body, { key: "n", metaKey: true });
    const d = await dialog();
    fireEvent.change(within(d).getByLabelText("Subjek"), { target: { value: "Sedang ditulis" } });
    fireEvent.click(within(toast).getByRole("button", { name: "Urungkan" }));
    await screen.findByText(/^Email tidak dikirim/);
    expect((within(d).getByLabelText("Subjek") as HTMLInputElement).value).toBe("Sedang ditulis");
    expect(await antrean(backend)).toEqual([["Satu", "Pengiriman dibatalkan"]]);
    fireEvent.click(within(d).getByRole("button", { name: "Buang draft" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Email baru" })).toBeNull());
    fireEvent.click(await screen.findByRole("button", { name: "Ubah" }));
    expect((within(await dialog()).getByLabelText("Subjek") as HTMLInputElement).value).toBe("Satu");
    await waitFor(async () => expect(await antrean(backend)).toEqual([]));
  });

  it("terlambat: pesan jelas dan jendela tulis tidak terbuka", async () => {
    const backend = await buka();
    const toast = await kirim("Satu");
    backend.undoSend = vi.fn(async () => { throw "Email sudah terkirim dan tidak bisa dibatalkan"; });
    fireEvent.click(within(toast).getByRole("button", { name: "Urungkan" }));
    await screen.findByText("Email sudah terkirim dan tidak bisa dibatalkan");
    expect(screen.queryByRole("dialog", { name: "Email baru" })).toBeNull();
  });
});
