import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Mailbox } from "./Mailbox";

const M1 = "Penawaran proyek migrasi email";
const PIKET = "Jadwal piket kantor";
const HOUR = 3600e3;

async function buka() {
  const backend = demoBackend();
  render(<Mailbox backend={backend} onAccount={() => {}} />);
  await waitFor(() => expect(card(M1)).toBeTruthy());
  return backend;
}
const card = (text: string) => screen.queryAllByText(text).map((x) => x.closest<HTMLElement>(".card")).find(Boolean);
const nav = () => screen.queryByTitle("Ditunda");
const inbox = async (b: ReturnType<typeof demoBackend>) => (await b.snapshot({ mailbox: null })).emails.map((m) => m.subject);
const pilih = (name: RegExp) => fireEvent.click(within(screen.getByRole("dialog", { name: "Tunda email" })).getByRole("button", { name }));

describe("tunda email", () => {
  afterEach(() => { vi.useRealTimers(); });

  it("z menunda, email hilang dari Kotak Masuk dan hitungan, lalu bisa diurungkan", async () => {
    const backend = await buka();
    const unread = () => screen.getByTitle("Kotak Masuk").querySelector(".count")?.textContent;
    await backend.action("seen", "m1", false);
    await waitFor(() => expect(unread()).toBeTruthy());
    const before = Number(unread());
    expect(nav()).toBeNull();
    fireEvent.contextMenu(card(M1)!);
    fireEvent.click(await screen.findByRole("menuitem", { name: "Tunda…" }));
    expect(screen.getByText(/komputer ini saja/)).toBeTruthy();
    pilih(/^Besok pagi/);
    await waitFor(() => expect(card(M1)).toBeUndefined());
    expect(Number(unread() ?? 0)).toBeLessThan(before);
    expect(nav()).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Urungkan" }));
    await waitFor(() => expect(card(M1)).toBeTruthy());
    expect(Number(unread())).toBe(before);
    expect(nav()).toBeNull();
  });

  it("pintasan z membuka pilihan waktu, dan pintasan lain diam selama itu", async () => {
    const backend = await buka();
    fireEvent.click(card(M1)!);
    fireEvent.keyDown(document.body, { key: "z" });
    expect(screen.getByRole("dialog", { name: "Tunda email" })).toBeTruthy();
    fireEvent.keyDown(document.body, { key: "#" });
    expect(await inbox(backend)).toContain(M1);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Tunda email" })).toBeNull();
  });

  it("waktu yang sudah lewat ditolak, tanggal pilihan dipakai", async () => {
    const backend = await buka();
    fireEvent.click(card(M1)!);
    fireEvent.click(within(document.querySelector<HTMLElement>(".tools")!).getByTitle("Tunda (Z)"));
    fireEvent.change(screen.getByLabelText("Tanggal"), { target: { value: "2020-01-01" } });
    pilih(/^Tunda$/);
    expect(screen.getByRole("alert").textContent).toBe("Pilih waktu yang belum lewat.");
    fireEvent.change(screen.getByLabelText("Tanggal"), { target: { value: "2099-05-06" } });
    fireEvent.change(screen.getByLabelText("Jam"), { target: { value: "09:30" } });
    pilih(/^Tunda$/);
    await waitFor(() => expect(card(M1)).toBeUndefined());
    const s = await backend.snapshot({ mailbox: null });
    expect(s.snoozed!.find((x) => x.id === "m1")!.until).toBe(new Date(2099, 4, 6, 9, 30).toISOString());
  });

  it("tampilan Ditunda memuat jam kembali dan tombol kembalikan, pencarian tetap menemukannya", async () => {
    const backend = await buka();
    await act(async () => { await backend.snooze(["m1"], new Date(Date.now() + 48 * HOUR).toISOString()); });
    await waitFor(() => expect(nav()).toBeTruthy());
    fireEvent.change(screen.getByPlaceholderText("Cari…"), { target: { value: "migrasi" } });
    await waitFor(() => expect(card(M1)).toBeTruthy());
    fireEvent.click(nav()!);
    await waitFor(() => expect(within(card(M1)!).getByText(/^Kembali /)).toBeTruthy());
    fireEvent.click(within(card(M1)!).getByRole("button", { name: "Kembalikan sekarang" }));
    await screen.findByText("Tidak ada email yang ditunda.");
    expect(await inbox(backend)).toContain(M1);
  });

  it("saat waktunya tiba kembali paling atas, belum dibaca, dan bertanda", async () => {
    // Email contoh bertanggal hari ini sampai 09.40, jadi jamnya dipasang malam. Hanya Date yang palsu.
    const night = new Date().setHours(22, 0, 0, 0);
    vi.useFakeTimers({ toFake: ["Date"], now: night });
    const backend = await buka();
    const last = (await backend.snapshot({ mailbox: null })).emails.at(-1)!;
    await backend.action("seen", last.id, true);
    await act(async () => { await backend.snooze([last.id], new Date(night + 80).toISOString()); });
    vi.setSystemTime(night + 1000);
    // Pengingat contoh memakai jam asli dan bisa berbunyi lebih dulu di komputer yang sibuk, jadi layar disegarkan sendiri.
    await act(async () => { await backend.snoozeUndo([]); });
    await waitFor(() => {
      const first = document.querySelector<HTMLElement>(".card")!;
      expect(first.querySelector(".card-subject")!.textContent).toBe(last.subject);
      expect(within(first).getByText("Kembali dari tunda")).toBeTruthy();
      expect(first.className).toContain("unread");
    });
    expect(nav()).toBeNull();
  });

  it("beberapa email dari kotak masuk gabungan ditunda di akun masing-masing", async () => {
    const backend = await buka();
    const work = backend.forAccount!("kerja@contoh.test");
    fireEvent.click(await screen.findByRole("button", { name: /^Semua kotak masuk/ }));
    await waitFor(() => expect(card(PIKET)).toBeTruthy());
    fireEvent.click(card(PIKET)!, { metaKey: true });
    fireEvent.click(card(M1)!, { metaKey: true });
    fireEvent.keyDown(document.body, { key: "z" });
    pilih(/^Besok pagi/);
    await waitFor(() => { expect(card(PIKET)).toBeUndefined(); expect(card(M1)).toBeUndefined(); });
    expect(await inbox(work)).not.toContain(PIKET);
    expect(await inbox(backend)).not.toContain(M1);
    fireEvent.click(nav()!);
    await waitFor(() => { expect(card(PIKET)).toBeTruthy(); expect(card(M1)).toBeTruthy(); });
    fireEvent.click(screen.getByRole("button", { name: "Urungkan" }));
    await waitFor(async () => expect(await inbox(work)).toContain(PIKET));
    expect(await inbox(backend)).toContain(M1);
  });

  it("email di luar Kotak Masuk tidak bisa ditunda", async () => {
    const backend = await buka();
    await act(async () => { await backend.action("move", "m1", undefined, "archive"); });
    fireEvent.click(screen.getByTitle("Arsip"));
    await waitFor(() => expect(card(M1)).toBeTruthy());
    fireEvent.click(card(M1)!);
    expect((screen.getByTitle("Tunda (Z)") as HTMLButtonElement).disabled).toBe(true);
    fireEvent.keyDown(document.body, { key: "z" });
    expect(await screen.findByText("Hanya email di Kotak Masuk yang bisa ditunda.")).toBeTruthy();
  });
});

describe("tandai semua dibaca", () => {
  it("melewati email yang sedang ditunda", async () => {
    const b = demoBackend();
    const mail = (await b.snapshot({ mailbox: null })).emails.find((m) => m.unread)!;
    await b.snooze([mail.id], new Date(Date.now() + 3600_000).toISOString());
    await b.markFolderRead("inbox");
    const after = await b.snapshot({ mailbox: null });
    expect(after.emails.some((m) => m.unread)).toBe(false);
    expect(after.waiting!.find((m) => m.id === mail.id)!.unread).toBe(true);
  });
});
