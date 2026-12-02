import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, Calendar as Kalender, CalendarEvent, EventInput, Occurrence } from "../data/backend";
import { Calendar } from "./Calendar";
import { formatMonthTitle, toDateInput } from "./calendarGrid";

const kalender: Kalender[] = [
  { id: "cal1", name: "Pribadi", color: "#4f6bed", isDefault: true, isVisible: true, canWrite: true },
];

function occurrence(judul: string, tanggal: Date, jam: number): Occurrence {
  const mulai = new Date(tanggal.getFullYear(), tanggal.getMonth(), tanggal.getDate(), jam, 0);
  const selesai = new Date(mulai.getTime() + 3600000);
  return {
    eventId: `ev-${judul}`,
    calendarId: "cal1",
    title: judul,
    startUtc: mulai.toISOString(),
    endUtc: selesai.toISOString(),
    allDay: false,
    color: "#4f6bed",
    recurring: false,
    localStart: `${toDateInput(mulai)}T${String(jam).padStart(2, "0")}:00:00`,
  };
}

function setup(occurrences: Occurrence[] = []) {
  const backend = {
    account: "budi@contoh.test",
    live: true,
    labels: [],
    calendars: vi.fn(async () => kalender),
    calendarRange: vi.fn(async () => occurrences),
    getEvent: vi.fn(async (id: string) => ({ id } as unknown as CalendarEvent)),
    saveEvent: vi.fn(async (input: EventInput) => ({ ...input, id: "ev9" }) as unknown as CalendarEvent),
    deleteEvent: vi.fn(async () => {}),
    subscribe: vi.fn(() => () => {}),
  } as unknown as Backend;
  render(<Calendar backend={backend} />);
  return backend;
}

describe("Calendar", () => {
  it("menampilkan judul bulan dan nama hari", async () => {
    setup();
    const judul = formatMonthTitle(new Date());
    expect(await screen.findByText(judul)).toBeTruthy();
    for (const hari of ["Sen", "Sel", "Rab", "Kam", "Jum", "Sab", "Min"]) {
      expect(screen.getByText(hari)).toBeTruthy();
    }
  });

  it("menampilkan chip acara dan sisa yang tidak dimuat", async () => {
    const hari = new Date();
    setup([
      occurrence("Rapat satu", hari, 9),
      occurrence("Rapat dua", hari, 10),
      occurrence("Rapat tiga", hari, 11),
      occurrence("Rapat empat", hari, 13),
    ]);
    expect((await screen.findAllByText("Rapat satu")).length).toBeGreaterThan(0);
    expect(screen.getByText("+1 lagi")).toBeTruthy();
    // Kotak tanggal hanya memuat 3 chip. Panel agenda di kanan memang memuat semuanya.
    const chip = Array.from(document.querySelectorAll(".cal-chip-title")).map((el) => el.textContent);
    expect(chip).toEqual(["Rapat satu", "Rapat dua", "Rapat tiga"]);
    expect(document.querySelectorAll(".cal-agenda-item")).toHaveLength(4);
  });

  it("tombol bulan berikutnya memuat rentang baru", async () => {
    const backend = setup();
    await waitFor(() => expect(backend.calendarRange).toHaveBeenCalled());
    const pertama = (backend.calendarRange as ReturnType<typeof vi.fn>).mock.calls[0];
    fireEvent.click(screen.getByRole("button", { name: "Bulan berikutnya" }));
    await waitFor(() => expect(backend.calendarRange).toHaveBeenCalledTimes(2));
    const kedua = (backend.calendarRange as ReturnType<typeof vi.fn>).mock.calls[1];
    expect(kedua[0]).not.toBe(pertama[0]);
  });

  it("menolak waktu selesai sebelum waktu mulai", async () => {
    const backend = setup();
    fireEvent.click(await screen.findByRole("button", { name: /Acara baru/i }));
    fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "Rapat" } });
    fireEvent.change(screen.getByLabelText("Mulai"), { target: { value: "2026-12-03" } });
    fireEvent.change(screen.getByLabelText("Jam mulai"), { target: { value: "10:00" } });
    fireEvent.change(screen.getByLabelText("Selesai"), { target: { value: "2026-12-03" } });
    fireEvent.change(screen.getByLabelText("Jam selesai"), { target: { value: "09:00" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Waktu selesai harus setelah waktu mulai."));
    expect(backend.saveEvent).not.toHaveBeenCalled();
  });

  it("menyimpan acara sekali dengan isian yang benar", async () => {
    const backend = setup();
    fireEvent.click(await screen.findByRole("button", { name: /Acara baru/i }));
    fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "Rapat rilis" } });
    fireEvent.change(screen.getByLabelText("Mulai"), { target: { value: "2026-12-03" } });
    fireEvent.change(screen.getByLabelText("Jam mulai"), { target: { value: "10:00" } });
    fireEvent.change(screen.getByLabelText("Selesai"), { target: { value: "2026-12-03" } });
    fireEvent.change(screen.getByLabelText("Jam selesai"), { target: { value: "11:30" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await waitFor(() => expect(backend.saveEvent).toHaveBeenCalledTimes(1));
    const dikirim = (backend.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0];
    expect(dikirim.title).toBe("Rapat rilis");
    expect(dikirim.start).toBe("2026-12-03T10:00:00");
    expect(dikirim.duration).toBe("PT1H30M");
    expect(dikirim.repeat).toBe("none");
  });

  it("hapus butuh dua klik", async () => {
    const backend = setup([occurrence("Rapat satu", new Date(), 9)]);
    fireEvent.click((await screen.findAllByText("Rapat satu"))[0]);
    fireEvent.click(screen.getByRole("button", { name: /Hapus$/ }));
    expect(backend.deleteEvent).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));
    await waitFor(() => expect(backend.deleteEvent).toHaveBeenCalledWith("ev-Rapat satu"));
  });
});
