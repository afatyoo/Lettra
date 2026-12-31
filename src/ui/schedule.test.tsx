import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Mailbox } from "./Mailbox";
import { dayToUtc, pickedTime, quickTimes, utcToDay } from "./schedule";
import { toDateInput } from "./calendarGrid";

describe("pilihan waktu", () => {
  const cepat = (now: Date) => quickTimes(now).map((q) => [q.id, toDateInput(q.at), q.at.getHours()]);
  it("besok dan Senin jam 08.00 waktu setempat", () => {
    expect(cepat(new Date(2026, 11, 24, 21))).toEqual([["tomorrow", "2026-12-25", 8], ["monday", "2026-12-28", 8]]);
    expect(cepat(new Date(2026, 11, 28, 7))).toEqual([["tomorrow", "2026-12-29", 8], ["monday", "2027-01-04", 8]]);
    expect(cepat(new Date(2026, 11, 27, 9))).toEqual([["tomorrow", "2026-12-28", 8]]);
  });
  it("tanggal atau jam kosong tidak menghasilkan waktu", () => {
    expect(pickedTime("", "08:00")).toBeNull();
    expect(pickedTime("2026-12-24", "")).toBeNull();
    expect(pickedTime("2026-12-24", "08:30")).toEqual(new Date(2026, 11, 24, 8, 30));
  });
});

const dialog = () => screen.findByRole("dialog", { name: "Email baru" });
async function tulis(subject: string) {
  const backend = demoBackend();
  render(<Mailbox backend={backend} onAccount={() => {}} />);
  await screen.findByText("Penawaran proyek migrasi email");
  fireEvent.keyDown(document.body, { key: "n", metaKey: true });
  const d = await dialog();
  fireEvent.change(within(d).getByLabelText("Kepada"), { target: { value: "budi@contoh.test" } });
  fireEvent.change(within(d).getByLabelText("Subjek"), { target: { value: subject } });
  fireEvent.click(within(d).getByRole("button", { name: "Jadwalkan kirim" }));
  return { backend, d };
}
const antrean = async (b: ReturnType<typeof demoBackend>) => (await b.snapshot({ mailbox: null }, 10)).outbox;
async function jadwalkan(subject: string) {
  const { backend, d } = await tulis(subject);
  fireEvent.click(within(d).getByRole("button", { name: "Besok 08.00" }));
  expect(d.textContent).toContain("Lettra harus terbuka saat itu");
  fireEvent.click(within(d).getByRole("button", { name: /^Jadwalkan(?! kirim)/ }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Email baru" })).toBeNull());
  return backend;
}

describe("kirim terjadwal", () => {
  beforeEach(() => localStorage.clear());

  it("menunggu di Kotak Keluar dengan waktunya, lalu bisa dikirim sekarang", async () => {
    const backend = await jadwalkan("Laporan");
    expect((await antrean(backend))[0].sendAt).toBe(quickTimes()[0].at.toISOString());
    expect(screen.queryByText("Mengirim: Laporan")).toBeNull();
    await screen.findByText(/^Terjadwal .+Lettra harus terbuka/);
    const now = vi.spyOn(backend, "sendNow");
    fireEvent.click(screen.getByRole("button", { name: "Kirim sekarang" }));
    await waitFor(() => expect(screen.queryByText(/^Terjadwal/)).toBeNull());
    expect(now).toHaveBeenCalledTimes(1);
  });

  it("kembali menjadi draft membawa jadwalnya", async () => {
    const backend = await jadwalkan("Laporan");
    fireEvent.click(await screen.findByRole("button", { name: "Ubah" }));
    const d = await dialog();
    expect((within(d).getByLabelText("Subjek") as HTMLInputElement).value).toBe("Laporan");
    expect(within(d).getByRole("button", { name: /^Jadwalkan(?! kirim)/ })).toBeTruthy();
    await waitFor(async () => expect(await antrean(backend)).toEqual([]));
    fireEvent.click(within(d).getByRole("button", { name: "Jadwalkan kirim" }));
    fireEvent.click(within(d).getByRole("button", { name: "Batalkan jadwal" }));
    expect(within(d).getByRole("button", { name: /^Kirim/ })).toBeTruthy();
  });

  it("Ubah saat jendela tulis terpakai: tulisan yang terbuka disimpan sebagai draft", async () => {
    await jadwalkan("Laporan");
    fireEvent.keyDown(document.body, { key: "n", metaKey: true });
    fireEvent.change(within(await dialog()).getByLabelText("Subjek"), { target: { value: "Sedang ditulis" } });
    fireEvent.click(screen.getByRole("button", { name: "Ubah" }));
    await waitFor(async () => expect((within(await dialog()).getByLabelText("Subjek") as HTMLInputElement).value).toBe("Laporan"));
    expect(within(await screen.findByRole("region", { name: "Draft di komputer ini" })).getByText("Sedang ditulis")).toBeTruthy();
  });

  it("dibuang dari Kotak Keluar", async () => {
    const backend = await jadwalkan("Laporan");
    fireEvent.click(await screen.findByRole("button", { name: "Buang" }));
    await waitFor(async () => expect(await antrean(backend)).toEqual([]));
  });

  it("waktu yang sudah lewat ditolak dengan pesan jelas", async () => {
    const { d } = await tulis("Laporan");
    fireEvent.change(within(d).getByLabelText("Tanggal kirim"), { target: { value: "2020-01-01" } });
    fireEvent.click(within(d).getByRole("button", { name: "Pakai waktu ini" }));
    expect((await within(d).findByRole("alert")).textContent).toBe("Waktu kirim sudah lewat. Pilih waktu lain.");
    expect(within(d).getByRole("button", { name: /^Kirim/ })).toBeTruthy();
  });

  it("jadwal yang lewat selama draft terbuka tidak ikut terkirim", async () => {
    const { backend, d } = await tulis("Laporan");
    const send = vi.spyOn(backend, "send");
    fireEvent.click(within(d).getByRole("button", { name: "Besok 08.00" }));
    const jam = vi.spyOn(Date, "now").mockReturnValue(Date.now() + 3 * 86400000);
    try {
      fireEvent.click(within(d).getByRole("button", { name: /^Jadwalkan(?! kirim)/ }));
      expect((await within(d).findByRole("alert")).textContent).toContain("sudah lewat");
      expect(send).not.toHaveBeenCalled();
    } finally { jam.mockRestore(); }
  });
});

describe("hari balasan otomatis", () => {
  it("satu hari penuh waktu setempat, dan terbaca kembali sebagai hari yang sama", () => {
    for (const day of ["2026-12-20", "2026-07-01"]) {
      const from = dayToUtc(day, false)!;
      const to = dayToUtc(day, true)!;
      const [y, m, d] = day.split("-").map(Number);
      expect(new Date(from)).toEqual(new Date(y, m - 1, d));
      expect(new Date(to)).toEqual(new Date(y, m - 1, d, 23, 59, 59));
      expect(from).toHaveLength(20);
      expect([utcToDay(from, false), utcToDay(to, true)]).toEqual([day, day]);
    }
    expect(dayToUtc("", false)).toBeNull();
    expect(utcToDay(null, true)).toBe("");
  });
  it("tanggal dari versi lama tetap, dan akhir tepat tengah malam berarti hari sebelumnya", () => {
    expect(utcToDay("2026-12-20T00:00:00Z", false)).toBe("2026-12-20");
    expect(utcToDay("2026-12-31T23:59:59Z", true)).toBe("2026-12-31");
    expect(utcToDay(new Date(2027, 0, 1).toISOString(), true)).toBe("2026-12-31");
  });
});
