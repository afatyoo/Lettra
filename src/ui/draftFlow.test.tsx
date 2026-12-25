import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Mailbox } from "./Mailbox";

const dialog = () => screen.findByRole("dialog", { name: "Email baru" });
const subjek = async () => (within(await dialog()).getByLabelText("Subjek") as HTMLInputElement).value;
const daftar = () => screen.findByRole("region", { name: "Draft di komputer ini" });
const baru = () => fireEvent.keyDown(document.body, { key: "n", metaKey: true });
const tutup = () => fireEvent.click(screen.getByRole("button", { name: "Tutup, draft disimpan" }));

async function buka(backend = demoBackend()) {
  render(<Mailbox backend={backend} onAccount={() => {}} />);
  await screen.findByText("Penawaran proyek migrasi email");
  return backend;
}
async function tulis(subject: string, body: string) {
  const d = await dialog();
  fireEvent.change(within(d).getByLabelText("Kepada"), { target: { value: "budi@contoh.test" } });
  fireEvent.change(within(d).getByLabelText("Subjek"), { target: { value: subject } });
  const el = within(d).getByRole("textbox", { name: "Isi email" });
  el.innerHTML = `<p>${body}</p>`;
  fireEvent.input(el);
}

beforeEach(() => localStorage.clear());

describe("beberapa draft sekaligus", () => {
  it("email baru selalu kosong, dan yang pertama tetap ada", async () => {
    await buka();
    baru();
    await tulis("Satu", "Isi satu");
    baru();
    await waitFor(async () => expect(await subjek()).toBe(""));
    await tulis("Dua", "Isi dua");
    tutup();
    const list = await daftar();
    expect(within(list).getByText("Satu")).toBeTruthy();
    expect(within(list).getAllByText("budi@contoh.test")).toHaveLength(2);
    fireEvent.click(within(list).getByRole("button", { name: "Lanjutkan draft Satu" }));
    await waitFor(async () => expect(await subjek()).toBe("Satu"));
    expect((await dialog()).querySelector(".editor")!.textContent).toBe("Isi satu");
    expect(within(await daftar()).getByText("Dua")).toBeTruthy();
    expect(within(await daftar()).queryByText("Satu")).toBeNull();
  });

  it("membalas saat jendela tulis terpakai tidak menghapus tulisan", async () => {
    await buka();
    baru();
    await tulis("Belum selesai", "Penting");
    fireEvent.contextMenu(screen.getAllByText("Penawaran proyek migrasi email")[0]);
    fireEvent.click(await screen.findByRole("menuitem", { name: "Balas" }));
    await waitFor(async () => expect(await subjek()).toMatch(/^Re: Penawaran/));
    expect(within(await daftar()).getByText("Belum selesai")).toBeTruthy();
  });

  it("mengirim satu draft tidak menyentuh draft lain, termasuk di server", async () => {
    const backend = demoBackend();
    let n = 0;
    backend.saveDraft = vi.fn(async () => `srv-${(n += 1)}`);
    backend.discardDraft = vi.fn(async () => {});
    await buka(backend);
    baru(); await tulis("Satu", "a"); tutup();
    await waitFor(() => expect(backend.saveDraft).toHaveBeenCalledTimes(1));
    baru(); await tulis("Dua", "b"); tutup();
    await waitFor(() => expect(backend.saveDraft).toHaveBeenCalledTimes(2));
    expect(vi.mocked(backend.saveDraft).mock.calls[1][0].id).toBeNull();
    fireEvent.click(within(await daftar()).getByRole("button", { name: "Lanjutkan draft Dua" }));
    fireEvent.click(within(await dialog()).getByRole("button", { name: /^Kirim/ }));
    await screen.findByText("Mengirim: Dua");
    await waitFor(() => expect(backend.discardDraft).toHaveBeenCalledWith("srv-2"));
    expect(backend.discardDraft).toHaveBeenCalledTimes(1);
    expect(within(await daftar()).getByText("Satu")).toBeTruthy();
    expect(within(await daftar()).queryByText("Dua")).toBeNull();
  });

  it("jendela yang tidak diisi tidak meninggalkan draft", async () => {
    await buka();
    baru(); await dialog(); tutup();
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Email baru" })).toBeNull());
    expect(screen.queryByRole("region", { name: "Draft di komputer ini" })).toBeNull();
  });

  it("draft yang dibuang dari daftar bisa diurungkan", async () => {
    await buka();
    baru(); await tulis("Salah buang", "Isi"); tutup();
    fireEvent.click(within(await daftar()).getByRole("button", { name: "Buang draft Salah buang" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Draft di komputer ini" })).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Urungkan" }));
    fireEvent.click(within(await daftar()).getByRole("button", { name: "Lanjutkan draft Salah buang" }));
    await waitFor(async () => expect(await subjek()).toBe("Salah buang"));
    expect((await dialog()).querySelector(".editor")!.textContent).toBe("Isi");
  });

  it("gagal menyimpan ditampilkan, dan tulisan tidak hilang saat jendela diganti", async () => {
    await buka();
    baru(); await dialog();
    const asli = Storage.prototype.setItem;
    const spy = vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (this: Storage, k: string, v: string) {
      if (k.startsWith("lettra.drafts.")) throw new DOMException("penuh", "QuotaExceededError");
      asli.call(this, k, v);
    });
    try {
      await tulis("Gambar besar", "Isi");
      expect((await screen.findByRole("alert")).textContent).toMatch(/^Penyimpanan penuh/);
      baru();
      fireEvent.click(within(await daftar()).getByRole("button", { name: "Lanjutkan draft Gambar besar" }));
      await waitFor(async () => expect(await subjek()).toBe("Gambar besar"));
      expect((await dialog()).querySelector(".editor")!.textContent).toBe("Isi");
    } finally { spy.mockRestore(); }
  });

  it("balasan dari akun lain tersimpan sebagai draft akun itu", async () => {
    const backend = demoBackend();
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: /^Semua kotak masuk/ }));
    fireEvent.contextMenu(await screen.findByText("Jadwal piket kantor"));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Balas" }));
    await tulis("Re: piket", "Siap");
    tutup();
    const list = await daftar();
    expect(list.textContent).toContain("kerja@contoh.test");
    fireEvent.click(within(list).getByRole("button", { name: "Lanjutkan draft Re: piket" }));
    expect(await screen.findByText("dari kerja@contoh.test")).toBeTruthy();
  });
});
