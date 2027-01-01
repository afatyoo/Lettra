import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { Task, TaskInput, TasksApi } from "../data/pim";
import { en } from "../locales/en";
import enTasks from "../locales/en-tasks";
import { Tasks } from "./Tasks";
import { addDays, dayText } from "./taskLists";

const day = (n: number) => dayText(addDays(new Date(), n));
const base = (over: Partial<Task>): Task => ({
  uid: "u", id: "m", title: "x", notes: "", due: null, start: null, timeZone: null, priority: "normal", status: "todo", percent: 0,
  completedAt: null, list: "", rule: null, alertMinutes: null, parent: null, order: 0, emailId: null, created: "2026-12-01T00:00:00Z", updated: "", ...over,
});

function setup(over: Partial<TasksApi> = {}, props: Partial<Parameters<typeof Tasks>[0]> = {}) {
  let data: Task[] = [
    base({ uid: "a", title: "Kirim penawaran", due: day(-1), list: "Kerja", emailId: "m1@contoh.test" }),
    base({ uid: "b", title: "Siapkan rapat", due: day(0), rule: { frequency: "monthly", interval: 1, count: null, until: null, byDay: ["fr"], nth: -1 }, extra: ["X-LAIN:1"] }),
    base({ uid: "b1", title: "Bagikan agenda", parent: "b", order: 0 }),
    base({ uid: "b2", title: "Buat slide", parent: "b", order: 1 }),
    base({ uid: "c", title: "Pesan tiket", due: day(3) }),
    base({ uid: "d", title: "Baca dokumen" }),
    base({ uid: "e", title: "Beli kado", status: "done", completedAt: "2026-01-01T00:00:00Z", list: "Rumah" }),
  ];
  let seq = 0;
  const mocks = {
    tasks: vi.fn(async () => structuredClone(data)),
    saveTask: vi.fn(async (input: TaskInput) => {
      const uid = input.uid || `baru${++seq}`;
      const saved = { ...(data.find((x) => x.uid === uid) ?? base({ uid })), ...input, uid, title: input.title.trim() };
      data = [...data.filter((x) => x.uid !== uid), saved];
      return structuredClone(saved);
    }),
    deleteTask: vi.fn(async (uid: string) => { data = data.filter((x) => x.uid !== uid && x.parent !== uid); }),
    toggleTask: vi.fn(async (uid: string, done: boolean) => { data = data.map((x) => (x.uid === uid ? { ...x, status: done ? "done" : "todo" } : x)); }),
    renameTaskList: vi.fn(async (from: string, to: string) => { data = data.map((x) => (x.list === from ? { ...x, list: to } : x)); }),
  };
  const api: typeof mocks = Object.assign(mocks, over);
  const ui = (refresh: number) => <Tasks backend={api} refresh={refresh} {...props} />;
  const view = render(ui(0));
  return { api, ...view, refresh: (n: number) => view.rerender(ui(n)), set: (fn: (d: Task[]) => Task[]) => { data = fn(data); } };
}

const row = (name: string) => screen.getByText(name).closest("button")!;
const title = () => screen.getByLabelText<HTMLInputElement>("Judul");
const type = (el: Element, value: string) => fireEvent.change(el, { target: { value } });
const nav = (name: RegExp) => fireEvent.click(within(screen.getByRole("navigation")).getByRole("button", { name }));
const flush = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));

beforeEach(() => localStorage.removeItem("lettra.taskLists:"));
afterEach(() => vi.useRealTimers());

describe("Tasks", () => {
  it("Hari ini memuat yang terlambat dan hari ini, tanpa subtugas", async () => {
    setup();
    await screen.findByText("Kirim penawaran");
    expect(screen.getByText("Siapkan rapat")).toBeTruthy();
    expect(screen.queryByText("Pesan tiket")).toBeNull();
    expect(screen.queryByText("Bagikan agenda")).toBeNull();
    expect(screen.getByText("Kemarin").className).toBe("late");
    expect(screen.getByLabelText("0 dari 2 subtugas selesai")).toBeTruthy();
    nav(/Semua/);
    expect(screen.queryByText("Beli kado")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sudah selesai (1)" }));
    expect(screen.getByText("Beli kado")).toBeTruthy();
  });

  it("tambah cepat mengikuti tampilan, dan teksnya kembali utuh kalau gagal", async () => {
    const { api } = setup();
    await screen.findByText("Kirim penawaran");
    const quick = screen.getByLabelText<HTMLInputElement>("Tambah tugas");
    type(quick, "Telepon Budi");
    fireEvent.keyDown(quick, { key: "Enter" });
    expect(await screen.findByText("Telepon Budi")).toBeTruthy();
    expect(api.saveTask).toHaveBeenLastCalledWith({ uid: "", title: "Telepon Budi", due: day(0) });
    expect(quick.value).toBe("");
    nav(/^Kerja/);
    api.saveTask.mockRejectedValueOnce("Server menutup koneksi");
    type(quick, "Cek kontrak");
    fireEvent.keyDown(quick, { key: "Enter" });
    expect((await screen.findByRole("alert")).textContent).toContain("Server menutup koneksi");
    expect(quick.value).toBe("Cek kontrak");
    expect(api.saveTask).toHaveBeenLastCalledWith({ uid: "", title: "Cek kontrak", list: "Kerja" });
  });

  it("simpan otomatis 800 ms setelah ketikan terakhir, dengan isi lengkap", async () => {
    vi.useFakeTimers();
    const { api } = setup();
    await flush();
    fireEvent.click(row("Siapkan rapat"));
    type(title(), "Siapkan rapat tim");
    await flush(700);
    type(title(), "Siapkan rapat tim ");
    await flush(700);
    expect(api.saveTask).not.toHaveBeenCalled();
    await flush(150);
    expect(api.saveTask).toHaveBeenCalledTimes(1);
    const sent = api.saveTask.mock.calls[0][0];
    expect(sent.extra).toEqual(["X-LAIN:1"]);
    expect(sent.rule?.nth).toBe(-1);
    expect(screen.getByText("Tersimpan")).toBeTruthy();
    // Server merapikan spasi, ketikan di layar tidak melompat.
    expect(title().value).toBe("Siapkan rapat tim ");
  });

  it("muat ulang tidak menghapus ketikan, tapi kolom lain ikut diperbarui", async () => {
    vi.useFakeTimers();
    const { refresh, set } = setup();
    await flush();
    fireEvent.click(row("Siapkan rapat"));
    type(title(), "Ketikan saya");
    set((d) => d.map((x) => (x.uid === "b" ? { ...x, title: "Dari server", notes: "Catatan server" } : x)));
    refresh(1);
    await flush();
    expect(title().value).toBe("Ketikan saya");
    expect(screen.getByLabelText<HTMLTextAreaElement>("Catatan").value).toBe("Catatan server");
  });

  it("tugas yang berubah di tempat lain digabung, dan ketikan beruntun tidak pernah ditolak", async () => {
    vi.useFakeTimers();
    const { api, set } = setup();
    let clock = 0;
    let rejected = 0;
    const save = api.saveTask.getMockImplementation()!;
    // Seperti pim_sync.rs: `updated` naik tiap simpan, dan versi basi ditolak.
    api.saveTask.mockImplementation(async (input) => {
      const old = (await api.tasks()).find((x) => x.uid === input.uid);
      if (old && input.updated && input.updated !== old.updated) { rejected += 1; throw "Tugas ini sudah diubah di tempat lain"; }
      return save({ ...input, updated: `v${++clock}` });
    });
    await flush();
    fireEvent.click(row("Siapkan rapat"));
    for (const text of ["Satu", "Dua", "Tiga"]) { type(title(), text); await flush(800); }
    expect(rejected).toBe(0);
    set((d) => d.map((x) => (x.uid === "b" ? { ...x, notes: "dari laptop lain", due: day(5), updated: "lain" } : x)));
    type(title(), "Empat");
    await flush(800);
    expect(rejected).toBe(1);
    expect((await api.tasks()).find((x) => x.uid === "b")).toMatchObject({ title: "Empat", notes: "dari laptop lain", due: day(5) });
    expect(screen.queryByRole("alert")).toBeNull();
    type(title(), "Lima");
    await flush(800);
    expect(rejected).toBe(1);
  });

  it("tugas yang sama bisa dibuka lagi dari pengingat setelah ditutup", async () => {
    const { api, rerender } = setup({}, { initialUid: "a", request: 1 });
    await screen.findByLabelText("Judul");
    fireEvent.click(screen.getByLabelText("Kembali"));
    expect(screen.queryByLabelText("Judul")).toBeNull();
    rerender(<Tasks backend={api} refresh={0} initialUid="a" request={2} />);
    expect(title().value).toBe("Kirim penawaran");
  });

  it("daftar tetap ada setelah tugas terakhirnya dihapus atau dipindah", async () => {
    setup();
    await screen.findByText("Kirim penawaran");
    nav(/Semua/);
    fireEvent.click(row("Kirim penawaran"));
    fireEvent.change(screen.getByLabelText("Daftar"), { target: { value: "Rumah" } });
    fireEvent.click(screen.getByLabelText("Kembali"));
    await waitFor(() => expect(localStorage.getItem("lettra.taskLists:")).toBe('["Kerja"]'));
    fireEvent.click(screen.getByRole("button", { name: /Sudah selesai \(/ }));
    for (const name of ["Beli kado", "Kirim penawaran"]) {
      fireEvent.click(row(name));
      fireEvent.click(screen.getByRole("button", { name: "Hapus" }));
      fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));
      await waitFor(() => expect(screen.queryByText(name)).toBeNull());
    }
    expect(await screen.findByRole("button", { name: "Menu Kerja" })).toBeTruthy();
    expect(await screen.findByRole("button", { name: "Menu Rumah" })).toBeTruthy();
  });

  it("simpanan satu tugas berurutan: jawaban lama tidak menimpa teks baru", async () => {
    vi.useFakeTimers();
    const waiting: (() => void)[] = [];
    const saveTask = vi.fn((input: TaskInput) => new Promise<Task>((ok) => waiting.push(() => ok(base({ ...input })))));
    setup({ saveTask });
    await flush();
    fireEvent.click(row("Siapkan rapat"));
    type(title(), "Satu");
    await flush(800);
    type(title(), "Dua");
    await flush(800);
    expect(saveTask).toHaveBeenCalledTimes(1);
    waiting[0]();
    await flush();
    expect(title().value).toBe("Dua");
    expect(saveTask).toHaveBeenCalledTimes(2);
    expect(saveTask.mock.calls[1][0].title).toBe("Dua");
    waiting[1]();
    await flush();
    expect(screen.getByText("Tersimpan")).toBeTruthy();
  });

  it("gagal simpan: ketikan tetap ada walau layar ditutup, dan bisa dicoba lagi", async () => {
    vi.useFakeTimers();
    const { api, unmount } = setup();
    await flush();
    fireEvent.click(row("Siapkan rapat"));
    api.saveTask.mockRejectedValue("Server menutup koneksi");
    type(title(), "Jangan hilang");
    await flush(800);
    expect(screen.getByRole("alert").textContent).toContain("Server menutup koneksi");
    unmount();
    await flush();
    render(<Tasks backend={api} refresh={0} />);
    await flush();
    expect(screen.getByText("Jangan hilang")).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toContain("Perubahan di 1 tugas belum tersimpan.");
    api.saveTask.mockImplementation(async (input) => base({ ...input }));
    fireEvent.click(screen.getByRole("button", { name: "Coba lagi" }));
    await flush();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(api.saveTask.mock.lastCall![0].title).toBe("Jangan hilang");
  });

  it("menyimpan saat pindah tugas; judul kosong kembali ke judul lama", async () => {
    const { api } = setup();
    await screen.findByText("Kirim penawaran");
    fireEvent.click(row("Siapkan rapat"));
    type(title(), "");
    expect(screen.getByText("Judul harus diisi")).toBeTruthy();
    type(screen.getByLabelText("Catatan"), "Bawa proyektor");
    fireEvent.click(row("Kirim penawaran"));
    await waitFor(() => expect(api.saveTask).toHaveBeenCalledTimes(1));
    expect(api.saveTask.mock.calls[0][0]).toMatchObject({ uid: "b", title: "Siapkan rapat", notes: "Bawa proyektor" });
    expect(screen.getByText("Siapkan rapat")).toBeTruthy();
  });

  it("aturan khusus dipertahankan dan bisa dikembalikan", async () => {
    const { api } = setup();
    await screen.findByText("Kirim penawaran");
    fireEvent.click(row("Siapkan rapat"));
    const repeat = screen.getByLabelText<HTMLSelectElement>("Ulangi");
    expect(repeat.selectedOptions[0].textContent).toBe("Khusus");
    type(repeat, "weekly");
    expect(repeat.value).toBe("weekly");
    type(repeat, "custom");
    fireEvent.click(row("Kirim penawaran"));
    await waitFor(() => expect(api.saveTask).toHaveBeenCalled());
    expect(api.saveTask.mock.calls[0][0].rule).toMatchObject({ byDay: ["fr"], nth: -1 });
  });

  it("mengosongkan lalu mengisi tanggal tidak menghilangkan jam", async () => {
    setup();
    await screen.findByText("Kirim penawaran");
    fireEvent.click(row("Siapkan rapat"));
    type(screen.getByLabelText("Jam (opsional)"), "09:30");
    type(screen.getByLabelText("Tenggat"), "");
    expect(screen.getByLabelText<HTMLSelectElement>("Pengingat").disabled).toBe(true);
    type(screen.getByLabelText("Tenggat"), day(1));
    expect(screen.getByLabelText<HTMLInputElement>("Jam (opsional)").value).toBe("09:30");
  });

  it("mencentang menyimpan ketikan dulu, lalu memuat ulang", async () => {
    const { api } = setup();
    await screen.findByText("Kirim penawaran");
    fireEvent.click(row("Siapkan rapat"));
    type(title(), "Rapat baru");
    fireEvent.click(within(screen.getByRole("region", { name: "Rincian tugas" })).getByLabelText("Selesaikan Rapat baru"));
    await waitFor(() => expect(api.toggleTask).toHaveBeenCalledWith("b", true));
    expect(api.saveTask.mock.invocationCallOrder[0]).toBeLessThan(api.toggleTask.mock.invocationCallOrder[0]);
    await waitFor(() => expect(api.tasks).toHaveBeenCalledTimes(2));
  });

  it("centang yang gagal kembali dan menampilkan error", async () => {
    setup({ toggleTask: vi.fn(async () => { throw "Server menutup koneksi"; }) });
    await screen.findByText("Kirim penawaran");
    const box = () => screen.getByLabelText<HTMLInputElement>("Selesaikan Kirim penawaran");
    fireEvent.click(box());
    expect((await screen.findByRole("alert")).textContent).toContain("Server menutup koneksi");
    expect(box().checked).toBe(false);
  });

  it("papan ketik: panah, spasi, Delete, Escape, dan tidak bocor ke pintasan email", async () => {
    const bocor = vi.fn();
    window.addEventListener("keydown", bocor);
    const { api } = setup();
    await screen.findByText("Kirim penawaran");
    const quick = screen.getByLabelText("Tambah tugas");
    quick.focus();
    fireEvent.keyDown(quick, { key: "ArrowDown" });
    expect(document.activeElement).toBe(row("Kirim penawaran"));
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(row("Siapkan rapat"));
    fireEvent.keyDown(document.activeElement!, { key: "Delete" });
    expect(screen.getByText("Hapus tugas ini beserta subtugasnya?")).toBeTruthy();
    expect(api.deleteTask).not.toHaveBeenCalled();
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByText("Hapus tugas ini beserta subtugasnya?")).toBeNull();
    fireEvent.keyDown(title(), { key: "Escape" });
    expect(document.activeElement).toBe(row("Siapkan rapat"));
    fireEvent.keyDown(document.activeElement!, { key: " " });
    await waitFor(() => expect(api.toggleTask).toHaveBeenCalledWith("b", true));
    expect(document.activeElement).toBe(row("Kirim penawaran"));
    expect(bocor).not.toHaveBeenCalled();
    window.removeEventListener("keydown", bocor);
  });

  it("menghapus tugas setelah konfirmasi", async () => {
    const { api } = setup();
    await screen.findByText("Kirim penawaran");
    fireEvent.click(row("Siapkan rapat"));
    const region = within(screen.getByRole("region", { name: "Rincian tugas" }));
    fireEvent.click(region.getByRole("button", { name: "Hapus" }));
    fireEvent.click(region.getByRole("button", { name: "Ya, hapus" }));
    await waitFor(() => expect(screen.queryByText("Siapkan rapat")).toBeNull());
    expect(api.deleteTask).toHaveBeenCalledWith("b");
    expect(screen.getByText("Pilih tugas untuk dilihat")).toBeTruthy();
  });

  it("subtugas: tambah, urutkan dengan tombol dan seret, hapus", async () => {
    const { api } = setup({}, { initialUid: "b1" });
    await screen.findByDisplayValue("Bagikan agenda");
    expect(title().value).toBe("Siapkan rapat");
    const add = screen.getByLabelText<HTMLInputElement>("Tambah subtugas");
    type(add, "Pesan ruang");
    fireEvent.keyDown(add, { key: "Enter" });
    await screen.findByDisplayValue("Pesan ruang");
    expect(api.saveTask).toHaveBeenLastCalledWith({ uid: "", title: "Pesan ruang", parent: "b", list: "", order: 2 });
    const order = () => screen.getAllByLabelText<HTMLInputElement>(/^Judul subtugas/).map((x) => x.value);
    fireEvent.click(screen.getByRole("button", { name: "Turunkan Bagikan agenda" }));
    expect(order()).toEqual(["Buat slide", "Bagikan agenda", "Pesan ruang"]);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Turunkan Bagikan agenda" }));
    const subs = document.querySelectorAll(".task-sub");
    fireEvent.dragStart(subs[2].querySelector(".task-grip")!);
    fireEvent.dragOver(subs[0]);
    fireEvent.drop(subs[0]);
    expect(order()).toEqual(["Pesan ruang", "Buat slide", "Bagikan agenda"]);
    fireEvent.click(screen.getByRole("button", { name: "Hapus Buat slide" }));
    fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));
    await waitFor(() => expect(order()).toEqual(["Pesan ruang", "Bagikan agenda"]));
    expect(api.deleteTask).toHaveBeenCalledWith("b2");
  });

  it("daftar: baru disimpan di perangkat, diubah nama, dihapus dengan konfirmasi", async () => {
    const { api } = setup();
    await screen.findByText("Kirim penawaran");
    fireEvent.click(screen.getByRole("button", { name: "Daftar baru" }));
    type(screen.getByLabelText("Nama daftar"), "kerja");
    fireEvent.keyDown(screen.getByLabelText("Nama daftar"), { key: "Enter" });
    expect(screen.getByText("Nama daftar sudah dipakai")).toBeTruthy();
    type(screen.getByLabelText("Nama daftar"), "Liburan");
    fireEvent.keyDown(screen.getByLabelText("Nama daftar"), { key: "Enter" });
    expect(localStorage.getItem("lettra.taskLists:")).toBe('["Liburan"]');
    expect(screen.getByRole("heading", { name: "Liburan" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Menu Kerja" }));
    fireEvent.click(screen.getByRole("button", { name: "Ubah nama" }));
    type(screen.getByLabelText("Nama daftar"), "Kantor");
    fireEvent.keyDown(screen.getByLabelText("Nama daftar"), { key: "Enter" });
    await screen.findByRole("button", { name: "Menu Kantor" });
    expect(api.renameTaskList).toHaveBeenCalledWith("Kerja", "Kantor");

    fireEvent.click(screen.getByRole("button", { name: "Menu Kantor" }));
    fireEvent.click(screen.getByRole("button", { name: "Hapus" }));
    expect(screen.getByText("Hapus daftar ini? Tugasnya tetap ada, tanpa daftar.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));
    await waitFor(() => expect(api.renameTaskList).toHaveBeenLastCalledWith("Kantor", ""));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Menu Kantor" })).toBeNull());
  });

  it("membuka email asal dan menampilkan catatan akun", async () => {
    const onOpenEmail = vi.fn();
    setup({}, { onOpenEmail, accountNote: "Hanya di perangkat ini" });
    await screen.findByText("Kirim penawaran");
    expect(screen.getByText("Hanya di perangkat ini")).toBeTruthy();
    fireEvent.click(row("Kirim penawaran"));
    fireEvent.click(screen.getByRole("button", { name: "Buka email" }));
    expect(onOpenEmail).toHaveBeenCalledWith("m1@contoh.test");
  });

  it("tugas yang dihapus di tempat lain disimpan lagi sebagai tugas baru, subtugasnya ikut induk baru", async () => {
    vi.useFakeTimers();
    const { api, set } = setup();
    await flush();
    fireEvent.click(row("Siapkan rapat"));
    set((d) => d.filter((x) => x.uid !== "b" && x.parent !== "b"));
    const real = api.saveTask.getMockImplementation()!;
    api.saveTask.mockImplementation(async (input) => {
      if (input.uid && !["baru1", "baru2"].includes(input.uid)) throw "Tugas tidak ditemukan";
      return real(input);
    });
    type(title(), "Tetap disimpan");
    type(screen.getByLabelText("Judul subtugas 1"), "Agenda baru");
    await flush(800);
    await flush();
    expect(title().value).toBe("Tetap disimpan");
    expect(screen.getByText("Tugas ini sudah dihapus di tempat lain, jadi disimpan lagi sebagai tugas baru.")).toBeTruthy();
    const calls = api.saveTask.mock.calls.map((c) => c[0]).filter((x) => x.uid === "");
    expect(calls.map((x) => [x.title, x.parent])).toEqual([["Tetap disimpan", null], ["Agenda baru", "baru1"]]);
    expect(screen.getByDisplayValue("Agenda baru")).toBeTruthy();
  });

  it("ketikan yang gagal tetap ada setelah pindah akun membuat backend baru", async () => {
    vi.useFakeTimers();
    const { api, unmount } = setup({ account: "budi@contoh.test" } as Partial<TasksApi>);
    await flush();
    fireEvent.click(row("Siapkan rapat"));
    api.saveTask.mockRejectedValue("Server menutup koneksi");
    type(title(), "Masih ada");
    await flush(800);
    unmount();
    render(<Tasks backend={{ ...api }} refresh={0} />);
    await flush();
    expect(screen.getByText("Masih ada")).toBeTruthy();
  });

  it("judul paling banyak 200 karakter", async () => {
    setup();
    await screen.findByText("Kirim penawaran");
    fireEvent.click(row("Siapkan rapat"));
    expect(title().maxLength).toBe(200);
    type(title(), "a".repeat(190));
    expect(screen.getByText("Judul paling banyak 200 karakter (190/200).")).toBeTruthy();
  });

  it("tugas berulang berikutnya muncul sekali, dan hilang lagi saat centang dibatalkan", async () => {
    const { api, set } = setup();
    api.toggleTask.mockImplementation(async (uid, done) => {
      set((d) => d.map((x) => (x.uid === uid ? { ...x, status: done ? "done" : "todo" } : x)));
      set((d) => (done ? [...d, base({ uid: "b-next", title: "Siapkan rapat", due: day(30) })] : d.filter((x) => x.uid !== "b-next")));
    });
    await screen.findByText("Kirim penawaran");
    nav(/Semua/);
    fireEvent.click(screen.getByLabelText("Selesaikan Siapkan rapat"));
    await waitFor(() => expect(screen.getAllByText("Siapkan rapat")).toHaveLength(1));
    await waitFor(() => expect(screen.getByText("Siapkan rapat").closest("button")!.dataset.uid).toBe("b-next"));
    fireEvent.click(screen.getByRole("button", { name: "Sudah selesai (2)" }));
    fireEvent.click(screen.getAllByLabelText("Selesaikan Siapkan rapat").find((x) => (x as HTMLInputElement).checked)!);
    await waitFor(() => expect(screen.getAllByText("Siapkan rapat")).toHaveLength(1));
    expect(screen.getByText("Siapkan rapat").closest("button")!.dataset.uid).toBe("b");
  });

  it("gagal memuat bisa dicoba lagi", async () => {
    const tasks = vi.fn<TasksApi["tasks"]>().mockRejectedValueOnce("Server menutup koneksi").mockResolvedValue([base({ uid: "a", title: "Muncul", due: day(0) })]);
    setup({ tasks });
    fireEvent.click(await screen.findByRole("button", { name: "Coba lagi" }));
    expect(await screen.findByText("Muncul")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("semua teks punya terjemahan Inggris, dan tidak ada yang berlebih", () => {
    const src = ["src/ui/Tasks.tsx", "src/ui/taskLists.ts", "src/data/demoTasks.ts"].map((f) => readFileSync(resolve(process.cwd(), f), "utf8")).join("\n");
    const used = new Set([...src.matchAll(/(?:\bt\(|\btext: |\btitle: |new Error\()"([^"]+)"/g)].map((m) => m[1]));
    expect([...used].filter((k) => !(k in en) && !(k in enTasks))).toEqual([]);
    expect(Object.keys(enTasks).filter((k) => !used.has(k))).toEqual([]);
    const names = (s: string) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
    for (const [k, v] of Object.entries(enTasks)) expect(names(v), k).toEqual(names(k));
  });
});
