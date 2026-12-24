import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Mailbox } from "./Mailbox";

const WORK = "kerja@contoh.test";
const PIKET = "Jadwal piket kantor";

async function buka() {
  const backend = demoBackend();
  render(<Mailbox backend={backend} onAccount={() => {}} />);
  fireEvent.click(await screen.findByRole("button", { name: /^Semua kotak masuk/ }));
  await screen.findByText(PIKET);
  return { backend, work: backend.forAccount!(WORK) };
}
const card = (text: string) => screen.getAllByText(text).map((x) => x.closest<HTMLElement>(".card")).find(Boolean)!;
const unread = async (b: ReturnType<typeof demoBackend>) => (await b.snapshot({ mailbox: null })).emails.find((m) => m.id === "m1")?.unread;

describe("layar kotak masuk gabungan", () => {
  it("menampilkan email semua akun beserta nama akunnya", async () => {
    await buka();
    expect(within(card(PIKET)).getByText(WORK)).toBeTruthy();
    expect(within(card("Penawaran proyek migrasi email")).getByText("uji@lettra.test")).toBeTruthy();
  });

  it("membuka email menandai dibaca di akun pemiliknya saja", async () => {
    const { backend, work } = await buka();
    const before = await unread(backend);
    fireEvent.click(card(PIKET));
    await waitFor(async () => expect(await unread(work)).toBe(false));
    expect(await unread(backend)).toBe(before);
    expect(document.querySelector(".reader .subject")?.textContent).toBe(PIKET);
  });

  it("balasan dikirim dari akun pemilik email", async () => {
    const { backend, work } = await buka();
    const wrong = vi.spyOn(backend, "send");
    const right = vi.spyOn(work, "send").mockResolvedValue(1);
    fireEvent.click(card(PIKET));
    await screen.findByRole("button", { name: "Opsi lainnya" });
    fireEvent.keyDown(document.body, { key: "r" });
    expect(await screen.findByText(`dari ${WORK}`)).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: /^Kirim/ }));
    await waitFor(() => expect(right).toHaveBeenCalled());
    expect(right.mock.calls[0][0].to).toBe("dewi@contoh.test");
    expect(wrong).not.toHaveBeenCalled();
  });

  it("hapus memindahkan ke Sampah akun pemilik, bukan akun yang dipilih", async () => {
    const { backend, work } = await buka();
    fireEvent.click(card(PIKET));
    fireEvent.keyDown(document.body, { key: "#" });
    await waitFor(async () => expect((await work.snapshot({ mailbox: "trash" })).emails.map((m) => m.subject)).toContain(PIKET));
    expect((await backend.snapshot({ mailbox: null })).emails.some((m) => m.id === "m1")).toBe(true);
  });

  it("pencarian mencakup semua akun", async () => {
    await buka();
    fireEvent.change(screen.getByPlaceholderText("Cari…"), { target: { value: "piket" } });
    await waitFor(() => expect(document.querySelectorAll(".card")).toHaveLength(1));
    expect(within(card(PIKET)).getByText(WORK)).toBeTruthy();
  });

  it("balas dari klik kanan menjawab email itu, bukan yang sedang terbuka", async () => {
    await buka();
    fireEvent.click(card("Penawaran proyek migrasi email"));
    fireEvent.contextMenu(card(PIKET));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Balas" }));
    expect(await screen.findByText(`dari ${WORK}`)).toBeTruthy();
    expect(screen.getByDisplayValue(`Re: ${PIKET}`)).toBeTruthy();
  });
});
