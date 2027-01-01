import { beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, Calendar as Kalender, CalendarEvent, EventInput, Occurrence } from "../data/backend";
import { Calendar, splitAttendees, type CalendarRequest } from "./Calendar";
import { formatMonthTitle, toDateInput } from "./calendarGrid";

const kalender: Kalender[] = [
  { id: "cal1", name: "Pribadi", color: "#4f6bed", canWrite: true },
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

function setup(occurrences: Occurrence[] = [], extra: Partial<Backend> = {}, request: CalendarRequest | null = null) {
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
    contacts: vi.fn(async () => [{ id: "k", name: "Sari", emails: [{ value: "sari@contoh.test" }], phones: [], organization: "" }]),
    importIcs: vi.fn(async () => 3),
    ...extra,
  } as unknown as Backend;
  render(<Calendar backend={backend} request={request} />);
  return backend;
}

describe("Calendar", () => {
  beforeEach(() => localStorage.clear());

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

  it("pindah bulan ikut memindah hari terpilih dan agendanya", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: new Date(2027, 0, 31, 12) });
    try {
      const rapat = occurrence("Rapat Februari", new Date(2027, 1, 28), 9);
      setup([], { calendarRange: vi.fn(async (from: string, to: string) => (rapat.startUtc >= from && rapat.startUtc < to ? [rapat] : [])) });
      const agenda = screen.getByLabelText("Agenda hari terpilih");
      await waitFor(() => expect(agenda.textContent).toContain("Tidak ada acara."));
      // 31 Januari jatuh ke hari terakhir Februari, bukan meluber ke Maret.
      fireEvent.click(screen.getByRole("button", { name: "Bulan berikutnya" }));
      expect(agenda.textContent).not.toContain("Tidak ada acara.");
      await waitFor(() => expect(agenda.textContent).toContain("Rapat Februari"));
      expect(agenda.querySelector("h3")?.textContent).toContain("28 Februari 2027");
    } finally {
      vi.useRealTimers();
    }
  });

  it("jawaban rentang lama yang terlambat tidak menimpa bulan yang dibuka", async () => {
    let lambat: (list: Occurrence[]) => void = () => {};
    const hari = new Date();
    const calendarRange = vi.fn(async () => [] as Occurrence[]).mockImplementationOnce(() => new Promise((ok) => { lambat = ok; }));
    setup([], { calendarRange });
    fireEvent.click(screen.getByRole("button", { name: "Bulan berikutnya" }));
    await screen.findByText("Tidak ada acara.");
    lambat([occurrence("Acara lama", new Date(hari.getFullYear(), hari.getMonth() + 1, 1), 9)]);
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.queryByText("Acara lama")).toBeNull();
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
    await waitFor(() => expect(backend.deleteEvent).toHaveBeenCalledWith("ev-Rapat satu", false));
  });

  it("peserta dan pengingat ikut dikirim", async () => {
    const backend = setup();
    fireEvent.click(await screen.findByRole("button", { name: /Acara baru/i }));
    fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "Rapat tim" } });
    fireEvent.change(screen.getByLabelText("Peserta"), { target: { value: "sari@contoh.test, budi@contoh.test" } });
    fireEvent.change(screen.getByLabelText("Pengingat"), { target: { value: "15" } });
    expect(screen.getByText("Server yang akan mengirim undangan.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await waitFor(() => expect(backend.saveEvent).toHaveBeenCalledTimes(1));
    const dikirim = (backend.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0];
    expect(dikirim.attendees).toEqual(["sari@contoh.test", "budi@contoh.test"]);
    expect(dikirim.alertMinutes).toBe(15);
  });

  it("tanpa pengingat mengirim null", async () => {
    const backend = setup();
    fireEvent.click(await screen.findByRole("button", { name: /Acara baru/i }));
    fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "X" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await waitFor(() => expect(backend.saveEvent).toHaveBeenCalled());
    expect((backend.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0].alertMinutes).toBeNull();
  });

  it("pilihan tampilan diingat dan memuat rentang minggu", async () => {
    const backend = setup();
    await waitFor(() => expect(backend.calendarRange).toHaveBeenCalled());
    fireEvent.click(screen.getByRole("button", { name: "Minggu" }));
    expect(localStorage.getItem("lettra.calendarView")).toBe("week");
    await waitFor(() => expect(document.querySelectorAll(".week-col")).toHaveLength(7));
    const calls = (backend.calendarRange as ReturnType<typeof vi.fn>).mock.calls;
    const [from, to] = calls[calls.length - 1];
    expect((new Date(to).getTime() - new Date(from).getTime()) / 86400000).toBeCloseTo(7, 0);
    expect(screen.getByRole("button", { name: "Minggu berikutnya" })).toBeTruthy();
  });

  it("tampilan tersimpan dipakai saat dibuka lagi", () => {
    localStorage.setItem("lettra.calendarView", "day");
    setup();
    expect(document.querySelectorAll(".week-col")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Hari berikutnya" })).toBeTruthy();
  });

  it("detail menampilkan peserta dan statusnya, ubah mengisi peserta", async () => {
    const ev = {
      id: "ev-Rapat satu", calendarId: "cal1", title: "Rapat satu", description: "Catatan", location: "Ruang 1", start: "", timeZone: null,
      duration: "PT1H", allDay: false, rules: [], excluded: [], overrides: null, organizerEmail: "budi@contoh.test",
      participants: [
        { id: "p1", name: "Budi", email: "budi@contoh.test", role: "owner", status: "accepted" },
        { id: "p2", name: "", email: "sari@contoh.test", role: "attendee", status: "tentative" },
      ],
      alerts: [{ id: "a1", offsetSeconds: -600, absolute: null }],
    } as CalendarEvent;
    setup([occurrence("Rapat satu", new Date(), 9)], { getEvent: vi.fn(async () => ev) });
    fireEvent.click((await screen.findAllByText("Rapat satu"))[0]);
    expect(await screen.findByText("Mungkin")).toBeTruthy();
    expect(screen.getByText("sari@contoh.test")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Ubah" }));
    expect((screen.getByLabelText("Peserta") as HTMLInputElement).value).toBe("sari@contoh.test");
    expect((screen.getByLabelText("Lokasi") as HTMLInputElement).value).toBe("Ruang 1");
    expect((screen.getByLabelText("Pengingat") as HTMLSelectElement).value).toBe("10");
  });

  describe("peserta dan pengingat acara lama", () => {
    const rapat = (extra: Partial<CalendarEvent> = {}) => ({
      id: "ev-Rapat satu", calendarId: "cal1", title: "Rapat satu", description: "", location: "", start: "2026-12-03T09:00:00", timeZone: "Asia/Jakarta",
      duration: "PT1H", allDay: false, rules: [], excluded: [], overrides: null, attendeesLoaded: true,
      participants: [{ id: "a1", name: "", email: "sari@contoh.test", role: "attendee", status: "accepted" }, { id: "a2", name: "", email: "tono@contoh.test", role: "optional", status: "" }],
      alerts: [{ id: "r", offsetSeconds: -1200, absolute: null }], ...extra,
    }) as CalendarEvent;
    const buka = async (ev: CalendarEvent) => {
      const b = setup([occurrence("Rapat satu", new Date(), 9)], { getEvent: vi.fn(async () => ev) });
      fireEvent.click((await screen.findAllByText("Rapat satu"))[0]);
      fireEvent.click(await screen.findByRole("button", { name: "Ubah" }));
      await screen.findByLabelText("Peserta");
      return b;
    };
    const simpan = async (b: Backend) => {
      fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
      await waitFor(() => expect(b.saveEvent).toHaveBeenCalled());
      return (b.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0] as EventInput;
    };

    it("pengingat khusus tampil dan tidak dikirim bila tidak diubah", async () => {
      const b = await buka(rapat());
      expect(screen.getByRole("option", { name: "20 menit sebelumnya" })).toBeTruthy();
      expect(await simpan(b)).toMatchObject({ alertChanged: false, alertMinutes: null });
    });

    it("mengirim peserta asal bersama perubahannya", async () => {
      const b = await buka(rapat());
      fireEvent.change(screen.getByLabelText("Peserta"), { target: { value: "sari@contoh.test" } });
      fireEvent.change(screen.getByLabelText("Pengingat"), { target: { value: "30" } });
      expect(await simpan(b)).toMatchObject({
        attendees: ["sari@contoh.test"], alertChanged: true, alertMinutes: 30,
        attendeesBefore: [{ email: "sari@contoh.test", optional: false }, { email: "tono@contoh.test", optional: true }],
      });
    });

    it("memberi tahu peserta hanya saat jam atau tempat berubah", async () => {
      const b = await buka(rapat());
      const info = () => screen.queryByText("Semua peserta akan dikirimi perubahan jam atau tempat ini.");
      fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "Judul lain" } });
      expect(info()).toBeNull();
      fireEvent.change(screen.getByLabelText("Lokasi"), { target: { value: "Ruang 9" } });
      expect(info()).toBeTruthy();
      expect(await simpan(b)).toMatchObject({ timeChanged: false, locationChanged: true });
    });

    it("jam yang berubah ditandai", async () => {
      const b = await buka(rapat());
      fireEvent.change(screen.getByLabelText("Jam selesai"), { target: { value: "23:59" } });
      expect(await simpan(b)).toMatchObject({ timeChanged: true, locationChanged: false });
    });

    it.each([
      ["rapat sendiri yang akan datang", 1, "ACCOUNT", true, false],
      ["rapat sendiri tanpa mengabari", 1, "ACCOUNT", true, true],
      ["rapat sendiri yang sudah lewat", -1, "ACCOUNT", false, false],
      ["rapat milik orang lain", 1, "lain@contoh.test", false, false],
    ])("hapus %s: pembatalan sesuai", async (_nama, hari, organizer, kirim, diam) => {
      const now = new Date();
      vi.useFakeTimers({ now: new Date(now.getFullYear(), now.getMonth(), 15, 12), toFake: ["Date"] });
      try {
        const b = setup([occurrence("Rapat satu", new Date(now.getFullYear(), now.getMonth(), 15 + hari), 9)], {});
        (b.getEvent as unknown) = vi.fn(async () => rapat({ organizerEmail: organizer === "ACCOUNT" ? b.account : organizer }));
        fireEvent.click((await screen.findAllByText("Rapat satu"))[0]);
        await screen.findByText("sari@contoh.test");
        fireEvent.click(screen.getByRole("button", { name: /Hapus$/ }));
        expect(!!screen.queryByText("Kabari peserta bahwa rapat ini batal?")).toBe(kirim);
        expect(!!screen.queryByRole("button", { name: "Hapus tanpa mengabari" })).toBe(kirim);
        fireEvent.click(screen.getByRole("button", { name: diam ? "Hapus tanpa mengabari" : kirim ? "Hapus dan kabari" : "Ya, hapus" }));
        await waitFor(() => expect(b.deleteEvent).toHaveBeenCalledWith("ev-Rapat satu", kirim && !diam));
      } finally {
        vi.useRealTimers();
      }
    });

    it("peserta yang belum dimuat tidak bisa diubah", async () => {
      const b = await buka(rapat({ participants: [], attendeesLoaded: false }));
      expect((screen.getByLabelText("Peserta") as HTMLInputElement).disabled).toBe(true);
      expect(screen.getByText(/Peserta belum berhasil dimuat/)).toBeTruthy();
      expect((await simpan(b)).attendeesBefore).toBeUndefined();
    });
  });

  it("buat acara dari email membuka form terisi", async () => {
    setup([], {}, { seq: 1, draft: { title: "Maintenance server", description: "Isi email" } });
    expect(await screen.findByRole("dialog", { name: "Acara baru" })).toBeTruthy();
    expect((screen.getByLabelText("Judul") as HTMLInputElement).value).toBe("Maintenance server");
    expect((screen.getByLabelText("Deskripsi") as HTMLTextAreaElement).value).toBe("Isi email");
    expect((screen.getByLabelText("Jam mulai") as HTMLInputElement).value).toMatch(/:00$/);
  });

  describe("acara beberapa hari dan isian waktu", () => {
    const isi = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
    const nilai = (label: string) => (screen.getByLabelText(label) as HTMLInputElement).value;
    const baru = async (b: Backend) => {
      await waitFor(() => expect(b.calendars).toHaveBeenCalled());
      fireEvent.click(await screen.findByRole("button", { name: /Acara baru/i }));
      isi("Judul", "Cuti");
      isi("Mulai", "2027-03-10");
      isi("Jam mulai", "09:00");
      isi("Selesai", "2027-03-10");
      isi("Jam selesai", "10:30");
    };
    const simpan = async (b: Backend) => {
      fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
      await waitFor(() => expect(b.saveEvent).toHaveBeenCalled());
      return (b.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0] as EventInput;
    };

    it("tampil di setiap hari yang dilewati, juga di agenda", async () => {
      const n = new Date();
      const d = (tgl: number) => new Date(n.getFullYear(), n.getMonth(), tgl);
      setup([{ ...occurrence("Cuti", d(10), 0), allDay: true, endUtc: d(13).toISOString() }]);
      await screen.findAllByText("Cuti");
      const hari = [...document.querySelectorAll(".cal-cell:not(.luar)")];
      expect(hari.filter((x) => x.querySelector(".cal-chip")).map((x) => x.querySelector(".cal-date")!.textContent)).toEqual(["10", "11", "12"]);
      fireEvent.click(hari[10]);
      expect(document.querySelector(".cal-agenda-day")!.textContent).toContain("Cuti");
    });

    it("sepanjang hari: hari selesai ikut dihitung", async () => {
      const b = setup();
      await baru(b);
      fireEvent.click(screen.getByLabelText("Semua hari"));
      expect(nilai("Selesai")).toBe("2027-03-10");
      isi("Selesai", "2027-03-12");
      expect(await simpan(b)).toMatchObject({ start: "2027-03-10T00:00:00", duration: "P3D" });
    });

    it("sepanjang hari yang sudah ada: tampil sampai hari terakhir dan tidak berubah saat disimpan", async () => {
      const ev = { id: "ev-Libur", calendarId: "cal1", title: "Libur", description: "", location: "", start: "2027-03-10T00:00:00", timeZone: null, duration: "P3D", allDay: true, rules: [], excluded: [], overrides: null } as CalendarEvent;
      const b = setup([occurrence("Libur", new Date(), 0)], { getEvent: vi.fn(async () => ev) });
      fireEvent.click((await screen.findAllByText("Libur"))[0]);
      fireEvent.click(screen.getByRole("button", { name: "Ubah" }));
      await screen.findByRole("dialog", { name: "Ubah acara" });
      expect(nilai("Selesai")).toBe("2027-03-12");
      expect(await simpan(b)).toMatchObject({ duration: "P3D", timeChanged: false });
    });

    it("semua hari dinyalakan lalu dimatikan: jam kembali", async () => {
      const b = setup();
      await baru(b);
      fireEvent.click(screen.getByLabelText("Semua hari"));
      fireEvent.click(screen.getByLabelText("Semua hari"));
      expect(await simpan(b)).toMatchObject({ start: "2027-03-10T09:00:00", duration: "PT1H30M" });
    });

    it("memindah mulai mempertahankan lama acara, juga saat tanggal sempat kosong", async () => {
      const b = setup();
      await baru(b);
      isi("Jam mulai", "23:00");
      expect([nilai("Selesai"), nilai("Jam selesai")]).toEqual(["2027-03-11", "00:30"]);
      isi("Mulai", "");
      isi("Mulai", "2027-04-01");
      expect(nilai("Selesai")).toBe("2027-04-02");
      expect(await simpan(b)).toMatchObject({ start: "2027-04-01T23:00:00", duration: "PT1H30M" });
    });

    it("isian yang sudah diubah tidak dibuang tanpa bertanya", async () => {
      const b = setup();
      await baru(b);
      fireEvent.keyDown(window, { key: "Escape" });
      expect(screen.getByRole("alertdialog", { name: "Buang perubahan acara ini?" })).toBeTruthy();
      fireEvent.keyDown(window, { key: "Escape" });
      expect(screen.queryByRole("alertdialog")).toBeNull();
      expect(nilai("Judul")).toBe("Cuti");
      fireEvent.click(document.querySelector(".overlay")!);
      fireEvent.click(screen.getByRole("button", { name: "Buang" }));
      expect(screen.queryByRole("dialog")).toBeNull();
    });
  });

  it("Exchange: impor .ics disembunyikan, acara baru tetap ada", async () => {
    setup([], { server: "ews:https://mail.contoh.test" });
    expect(await screen.findByRole("button", { name: /Acara baru/i })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Impor .ics" })).toBeNull();
  });

  it("Esc menutup form", async () => {
    setup();
    fireEvent.click(await screen.findByRole("button", { name: /Acara baru/i }));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("impor .ics mengirim base64 dan menampilkan jumlah", async () => {
    const backend = setup();
    const input = screen.getByTestId("ics-input") as HTMLInputElement;
    const file = new File(["BEGIN:VCALENDAR"], "a.ics", { type: "text/calendar" });
    fireEvent.change(input, { target: { files: [file] } });
    await waitFor(() => expect(backend.importIcs).toHaveBeenCalledWith(btoa("BEGIN:VCALENDAR")));
    expect(await screen.findByText("3 acara diimpor.")).toBeTruthy();
  });

  describe("mengubah seri", () => {
    const seri = (extra: Partial<CalendarEvent> = {}) => ({
      id: "ev-Seri", calendarId: "cal1", title: "Seri", description: "", location: "", start: "2026-01-30T09:00:00", timeZone: "America/New_York",
      duration: "PT1H", allDay: false, rules: [{ frequency: "monthly", interval: 1, count: null, until: null, byDay: ["fr"], nth: -1 }],
      excluded: ["2026-02-27T09:00:00"], overrides: { "2026-02-27T09:00:00": { excluded: true } }, ...extra,
    }) as CalendarEvent;
    const terkirim = (b: Backend) => (b.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0] as EventInput;
    async function buka(ev: CalendarEvent, pilihan = "Seluruh seri") {
      const backend = setup([{ ...occurrence("Seri", new Date(), 9), recurring: true }], { getEvent: vi.fn(async () => ev) });
      fireEvent.click((await screen.findAllByText("Seri"))[0]);
      fireEvent.click(screen.getByRole("button", { name: "Ubah" }));
      fireEvent.click(screen.getByRole("button", { name: pilihan }));
      await screen.findByRole("dialog", { name: "Ubah acara" });
      return backend;
    }
    const simpan = async (b: Backend) => {
      fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
      await waitFor(() => expect(b.saveEvent).toHaveBeenCalledTimes(1));
      return terkirim(b);
    };

    it("ganti judul saja: awal seri, aturan, dan pengecualian tetap", async () => {
      const b = await buka(seri());
      const pilihan = screen.getByLabelText("Ulangi") as HTMLSelectElement;
      expect(pilihan.selectedOptions[0].textContent).toBe("Khusus: Jumat terakhir setiap bulan");
      fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "Judul baru" } });
      const kirim = await simpan(b);
      expect(kirim).toMatchObject({ title: "Judul baru", start: "2026-01-30T09:00:00", timeZone: "America/New_York", duration: "PT1H", recurrence: "keep", excluded: ["2026-02-27T09:00:00"] });
      expect(kirim.rules).toEqual(seri().rules);
      expect(kirim.overrides).toBeUndefined();
    });

    it("kejadian yang diubah sendiri: rincian memakai miliknya, form memakai milik seri", async () => {
      const b = setup([{ ...occurrence("Pindah", new Date(), 13), recurring: true, location: "Ruang 9" }], { getEvent: vi.fn(async () => seri({ location: "Ruang 1" })) });
      fireEvent.click((await screen.findAllByText("Pindah"))[0]);
      expect(await screen.findByText("Ruang 9")).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Ubah" }));
      fireEvent.click(screen.getByRole("button", { name: "Seluruh seri" }));
      await screen.findByRole("dialog", { name: "Ubah acara" });
      expect(await simpan(b)).toMatchObject({ title: "Seri", location: "Ruang 1", start: "2026-01-30T09:00:00", recurrence: "keep" });
    });

    it("memilih opsi sederhana mengganti aturan", async () => {
      const b = await buka(seri());
      fireEvent.change(screen.getByLabelText("Ulangi"), { target: { value: "weekly" } });
      fireEvent.change(screen.getByLabelText("Berapa kali"), { target: { value: "4" } });
      const kirim = await simpan(b);
      expect(kirim).toMatchObject({ repeat: "weekly", repeatCount: 4, recurrence: "replace", excluded: [] });
      expect(kirim.rules).toBeUndefined();
    });

    it("kembali ke khusus memulihkan aturan dan jumlah asli", async () => {
      const asli = [{ frequency: "weekly", interval: 2, count: 8, until: null, byDay: ["mo", "we"], nth: null }];
      const b = await buka(seri({ rules: asli }));
      fireEvent.change(screen.getByLabelText("Ulangi"), { target: { value: "daily" } });
      fireEvent.change(screen.getByLabelText("Berapa kali"), { target: { value: "3" } });
      fireEvent.change(screen.getByLabelText("Ulangi"), { target: { value: "custom" } });
      expect((screen.getByLabelText("Berapa kali") as HTMLInputElement).value).toBe("8");
      expect(await simpan(b)).toMatchObject({ recurrence: "keep", rules: asli });
    });

    it("jam mulai berubah menggeser kunci pengecualian", async () => {
      const b = await buka(seri());
      fireEvent.change(screen.getByLabelText("Jam mulai"), { target: { value: "08:00" } });
      expect(await simpan(b)).toMatchObject({ start: "2026-01-30T08:00:00", recurrence: "keep", overrides: { "2026-02-27T08:00:00": { excluded: true } } });
    });

    it("kejadian seri Exchange tidak menawarkan pengulangan", async () => {
      const b = await buka(seri({ rules: [], excluded: [], overrides: null, seriesPart: true }), "Kejadian ini saja");
      expect(screen.queryByLabelText("Ulangi")).toBeNull();
      expect(screen.getByText("Acara ini bagian dari seri. Hanya kejadian ini yang diubah.")).toBeTruthy();
      expect(await simpan(b)).toMatchObject({ repeat: "none", recurrence: "keep" });
    });

    it("menandai deskripsi dan zona yang diubah", async () => {
      const b = await buka(seri({ description: "Lama", descriptionLoaded: true }));
      fireEvent.change(screen.getByLabelText("Deskripsi"), { target: { value: "Baru" } });
      expect(await simpan(b)).toMatchObject({ description: "Baru", descriptionChanged: true, descriptionLoaded: true, timeZoneChanged: false, titleChanged: false, calendarChanged: false });
    });

    it("acara seharian yang diberi jam ikut membawa zonanya", async () => {
      const b = await buka(seri({ allDay: true, timeZone: null, start: "2026-01-30T00:00:00", duration: "P1D" }));
      fireEvent.click(screen.getByLabelText("Semua hari"));
      expect(await simpan(b)).toMatchObject({ allDay: false, timeZoneChanged: true });
    });

    it("deskripsi yang belum dimuat tidak bisa diubah dan tidak ditandai", async () => {
      const b = await buka(seri({ descriptionLoaded: false }));
      expect((screen.getByLabelText("Deskripsi") as HTMLTextAreaElement).disabled).toBe(true);
      expect(screen.getByText("Deskripsi belum berhasil dimuat, jadi belum bisa diubah.")).toBeTruthy();
      expect(await simpan(b)).toMatchObject({ descriptionChanged: false, descriptionLoaded: false });
    });

    it("cache lama tanpa penanda: deskripsi tidak dianggap dimuat", async () => {
      const b = await buka(seri());
      expect((screen.getByLabelText("Deskripsi") as HTMLTextAreaElement).disabled).toBe(false);
      expect(await simpan(b)).toMatchObject({ descriptionChanged: false, descriptionLoaded: false });
    });

    it("mengosongkan lokasi ditandai", async () => {
      const b = await buka(seri({ location: "Ruang 1" }));
      fireEvent.change(screen.getByLabelText("Lokasi"), { target: { value: "" } });
      expect(await simpan(b)).toMatchObject({ location: "", locationChanged: true, descriptionChanged: false });
    });

    it("aturan dari aplikasi lain: tanggal tidak bisa dipindah", async () => {
      const b = await buka(seri({ rulesPartial: true }));
      fireEvent.change(screen.getByLabelText("Mulai"), { target: { value: "2026-02-02" } });
      fireEvent.change(screen.getByLabelText("Selesai"), { target: { value: "2026-02-02" } });
      fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
      expect((await screen.findByRole("alert")).textContent).toMatch(/tidak bisa dipindah/);
      expect(b.saveEvent).not.toHaveBeenCalled();
    });

    it("rincian gagal dimuat: form tidak dibuka", async () => {
      setup([occurrence("Seri", new Date(), 9)], { getEvent: vi.fn(async () => { throw "Acara tidak ditemukan"; }) });
      fireEvent.click((await screen.findAllByText("Seri"))[0]);
      fireEvent.click(screen.getByRole("button", { name: "Ubah" }));
      expect((await screen.findByRole("alert")).textContent).toBe("Acara tidak ditemukan");
      expect(screen.queryByRole("dialog", { name: "Ubah acara" })).toBeNull();
    });
  });

  it("splitAttendees", () => {
    expect(splitAttendees(" a@x.test, ;b@y.test\n")).toEqual(["a@x.test", "b@y.test"]);
  });

  it("tugas bertenggat tampil sebagai centang, bisa dicentang, dibuka, dan disaring", async () => {
    const hari = toDateInput(new Date());
    const tugas = [
      { uid: "t1", title: "Kirim laporan", due: hari, status: "todo" },
      { uid: "t2", title: "Sudah beres", due: `${hari}T08:00:00`, status: "done" },
    ];
    const toggleTask = vi.fn(async () => {});
    const onOpenTask = vi.fn();
    const backend = {
      account: "a", live: true, labels: [], calendars: vi.fn(async () => kalender), calendarRange: vi.fn(async () => []),
      subscribe: vi.fn(() => () => {}), tasks: vi.fn(async () => tugas), toggleTask,
    } as unknown as Backend;
    render(<Calendar backend={backend} onOpenTask={onOpenTask} />);
    const kotak = await screen.findAllByRole("checkbox", { name: "Selesaikan Kirim laporan" });
    expect(document.querySelector(".cal-task.done")?.textContent).toContain("Sudah beres");
    fireEvent.click(kotak[0]);
    expect(toggleTask).toHaveBeenCalledWith("t1", true);
    fireEvent.click(screen.getAllByRole("button", { name: "Kirim laporan" })[0]);
    expect(onOpenTask).toHaveBeenCalledWith("t1");
    fireEvent.click(screen.getByRole("button", { name: "Tugas" }));
    await waitFor(() => expect(document.querySelector(".cal-task")).toBeNull());
    expect(localStorage.getItem("lettra.calendarTasks")).toBe("off");
  });

  it("hanya baca: rincian tampil, tanpa tombol yang mengubah", async () => {
    const now = new Date();
    const b = setup([occurrence("Rapat satu", now, 9)], {});
    cleanup();
    render(<Calendar backend={b} readOnly request={{ draft: { title: "Dari email", description: "" }, seq: 1 }} />);
    fireEvent.click((await screen.findAllByText("Rapat satu"))[0]);
    expect(await screen.findByText("Hanya bisa dibaca")).toBeTruthy();
    for (const name of [/Acara baru/, /Impor .ics/, /^Ubah$/, /Hapus$/, /Simpan/]) expect(screen.queryByRole("button", { name })).toBeNull();
  });

  it("kalender yang hanya bisa dibaca tidak menawarkan ubah dan hapus, yang lain tetap", async () => {
    setup([occurrence("Rapat satu", new Date(), 9)], { calendars: vi.fn(async () => [{ ...kalender[0], canWrite: false }]) });
    fireEvent.click((await screen.findAllByText("Rapat satu"))[0]);
    expect(await screen.findByText("Hanya bisa dibaca")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Ubah$/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Acara baru/ })).toBeTruthy();
  });

  it.each([[true, 0], [false, 1]])("satu kejadian rapat (bagian seri: %s) menawarkan hapus diam-diam sesuai kemampuan server", async (seriesPart, n) => {
    const besok = new Date(Date.now() + 86400000);
    const o = occurrence("Rapat tim", besok, 9);
    const b = setup([o], { account: "saya@contoh.test", getEvent: vi.fn(async () => ({ id: o.eventId, calendarId: "cal1", title: o.title, description: "", location: "", start: o.localStart, timeZone: "UTC", duration: "PT1H", allDay: false, rules: [], seriesPart, organizerEmail: "saya@contoh.test", participants: [{ id: "a", name: "", email: "ani@contoh.test", role: "attendee", status: "accepted" }] }) as unknown as CalendarEvent) });
    cleanup();
    render(<Calendar backend={b} invites />);
    fireEvent.click((await screen.findAllByText("Rapat tim"))[0]);
    await screen.findByText("ani@contoh.test");
    fireEvent.click(screen.getByRole("button", { name: /Hapus$/ }));
    expect(await screen.findByRole("button", { name: "Hapus dan kabari" })).toBeTruthy();
    expect(screen.queryAllByRole("button", { name: "Hapus tanpa mengabari" })).toHaveLength(n);
  });

  describe("satu kejadian atau seluruh seri", () => {
    const o = { ...occurrence("Standup", new Date(Date.now() + 86400000), 9), recurring: true, localStart: "2027-01-06T09:00:00" };
    const ev = { id: o.eventId, calendarId: "cal1", title: "Standup", description: "Isi", location: "", start: "2027-01-04T09:00:00", timeZone: "Asia/Jakarta", duration: "PT30M", allDay: false, rules: [{ frequency: "daily", interval: 1, count: 5, until: null, byDay: [], nth: null }], excluded: [], overrides: null } as unknown as CalendarEvent;
    async function buka(invites: boolean | null = false, item = o, part: Partial<CalendarEvent> = {}, whole: Partial<CalendarEvent> = {}) {
      const b = setup([item], { getEvent: vi.fn(async (id: string) => (id.includes("#") ? { ...ev, id, start: id.split("#")[1], rules: [], seriesPart: true, ...part } : { ...ev, ...whole })) });
      cleanup();
      render(<Calendar backend={b} invites={invites} />);
      fireEvent.click((await screen.findAllByText("Standup"))[0]);
      await screen.findByText("Isi");
      return b;
    }
    const klik = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));

    it("mengubah kejadian ini saja", async () => {
      const b = await buka();
      klik("Ubah");
      klik("Kejadian ini saja");
      await screen.findByRole("dialog", { name: "Ubah acara" });
      expect((screen.getByLabelText("Mulai") as HTMLInputElement).value).toBe("2027-01-06");
      expect(screen.queryByLabelText("Ulangi")).toBeNull();
      fireEvent.change(screen.getByLabelText("Jam mulai"), { target: { value: "09:15" } });
      klik("Simpan");
      await waitFor(() => expect(b.saveEvent).toHaveBeenCalledTimes(1));
      expect((b.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0]).toMatchObject({ id: `${o.eventId}#2027-01-06T09:00:00`, start: "2027-01-06T09:15:00", duration: "PT30M", repeat: "none" });
    });

    it("mengubah seluruh seri tetap memakai awal seri", async () => {
      const b = await buka();
      klik("Ubah");
      klik("Seluruh seri");
      await screen.findByRole("dialog", { name: "Ubah acara" });
      fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "Baru" } });
      klik("Simpan");
      await waitFor(() => expect(b.saveEvent).toHaveBeenCalledTimes(1));
      expect((b.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0]).toMatchObject({ id: o.eventId, start: "2027-01-04T09:00:00", recurrence: "keep" });
    });

    it.each([["Kejadian ini saja", "Hapus kejadian ini saja?", `${o.eventId}#2027-01-06T09:00:00`], ["Seluruh seri", "Hapus seluruh seri?", o.eventId]])("menghapus: %s", async (pilihan, tanya, id) => {
      const b = await buka();
      klik(/Hapus$/);
      klik(pilihan);
      expect(screen.getByText(tanya)).toBeTruthy();
      expect(b.deleteEvent).not.toHaveBeenCalled();
      klik("Ya, hapus");
      await waitFor(() => expect(b.deleteEvent).toHaveBeenCalledWith(id, false));
    });

    const orang = [{ id: "1", name: "", email: "budi@contoh.test", role: "attendee", status: "accepted" }] as CalendarEvent["participants"];

    it("JMAP: kejadian yang sudah pernah diubah dibuka dengan isinya sendiri", async () => {
      const b = await buka(null, o, { title: "Khusus", start: "2027-01-06T13:00:00", participants: orang, organizerEmail: "" });
      klik("Ubah");
      klik("Kejadian ini saja");
      await screen.findByRole("dialog", { name: "Ubah acara" });
      expect((screen.getByLabelText("Judul") as HTMLInputElement).value).toBe("Khusus");
      expect((screen.getByLabelText("Jam mulai") as HTMLInputElement).value).toBe("13:00");
      expect((screen.getByLabelText("Kalender", { selector: "select" }) as HTMLSelectElement).disabled).toBe(true);
      expect((screen.getByLabelText("Peserta", { selector: "input" }) as HTMLInputElement).disabled).toBe(true);
      expect(screen.getByText("Peserta diubah lewat seluruh seri.")).toBeTruthy();
      fireEvent.change(screen.getByLabelText("Lokasi"), { target: { value: "Ruang 2" } });
      expect(screen.getByText("Semua peserta akan dikirimi perubahan jam atau tempat ini.")).toBeTruthy();
      klik("Simpan");
      await waitFor(() => expect(b.saveEvent).toHaveBeenCalledTimes(1));
      expect((b.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0]).toMatchObject({ id: `${o.eventId}#2027-01-06T09:00:00`, locationChanged: true, timeChanged: false });
    });

    const tukar = { seriesPart: true, rules: [], descriptionLoaded: true } as Partial<CalendarEvent>;

    it("Exchange: seluruh seri hanya mengirim yang diubah, tanpa jam", async () => {
      const b = await buka(null, { ...o, recurring: false }, {}, tukar);
      klik("Ubah");
      klik("Seluruh seri");
      await screen.findByRole("dialog", { name: "Ubah acara" });
      for (const label of ["Mulai", "Jam mulai", "Peserta", "Ulangi", "Zona waktu"]) expect(screen.queryByLabelText(label)).toBeNull();
      fireEvent.change(screen.getByLabelText("Judul"), { target: { value: "Baru" } });
      klik("Simpan");
      await waitFor(() => expect(b.saveEvent).toHaveBeenCalledTimes(1));
      expect((b.saveEvent as ReturnType<typeof vi.fn>).mock.calls[0][0]).toMatchObject({ id: o.eventId, wholeSeries: true, titleChanged: true, locationChanged: false, descriptionChanged: false });
    });

    it.each([["Kejadian ini saja", false], ["Seluruh seri", true]])("Exchange: menghapus %s", async (pilihan, seri) => {
      const b = await buka(null, { ...o, recurring: false }, {}, tukar);
      klik(/Hapus$/);
      klik(pilihan as string);
      klik("Ya, hapus");
      await waitFor(() => expect(b.deleteEvent).toHaveBeenCalledWith(o.eventId, false, seri));
    });

    it("tanpa pilihan pada seri yang belum terkirim", async () => {
      await buka(true, { ...o, eventId: "local-1" });
      klik("Ubah");
      expect(screen.queryByText("Ubah yang mana?")).toBeNull();
    });
  });

  it("server tanpa undangan: peserta terkunci dengan penjelasan", async () => {
    const b = setup();
    cleanup();
    render(<Calendar backend={b} invites={false} />);
    fireEvent.click(await screen.findByRole("button", { name: /Acara baru/ }));
    expect((screen.getByLabelText("Peserta") as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText(/tidak mengirim undangan/)).toBeTruthy();
  });
});
