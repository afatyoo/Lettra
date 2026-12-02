import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import type { Backend, Contact } from "../data/backend";
import { Contacts } from "./Contacts";

const kontak: Contact[] = [
  { id: "k1", name: "Budi Santoso", emails: [{ value: "budi@contoh.test", label: "work" }], phones: [{ value: "+62 812 0000 0001" }], organization: "PT Contoh", addressBookId: "b" },
  { id: "k2", name: "Sari Wijaya", emails: [{ value: "sari@contoh.test" }], phones: [], organization: "", addressBookId: "b" },
];

function setup(over: Partial<Backend> = {}) {
  const backend = {
    account: "budi@contoh.test",
    live: true,
    labels: [],
    contacts: vi.fn(async () => kontak),
    saveContact: vi.fn(async (input: Parameters<Backend["saveContact"]>[0]) => ({ ...input, id: "k9", addressBookId: "b" }) as Contact),
    deleteContact: vi.fn(async () => {}),
    subscribe: vi.fn(() => () => {}),
    ...over,
  } as unknown as Backend;
  const onCompose = vi.fn();
  render(<Contacts backend={backend} onCompose={onCompose} />);
  return { backend, onCompose };
}

describe("Contacts", () => {
  it("menampilkan daftar kontak dari backend", async () => {
    setup();
    expect(await screen.findByText("Budi Santoso")).toBeTruthy();
    expect(screen.getByText("Sari Wijaya")).toBeTruthy();
  });

  it("mencari setelah jeda 200 ms", async () => {
    vi.useFakeTimers();
    const { backend } = setup();
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    fireEvent.change(screen.getByLabelText("Cari kontak"), { target: { value: "sari" } });
    expect(backend.contacts).not.toHaveBeenLastCalledWith("sari");
    await act(async () => { await vi.advanceTimersByTimeAsync(250); });
    expect(backend.contacts).toHaveBeenLastCalledWith("sari");
    vi.useRealTimers();
  });

  it("menampilkan rincian saat kontak dipilih", async () => {
    setup();
    fireEvent.click(await screen.findByText("Budi Santoso"));
    expect(screen.getByText("PT Contoh")).toBeTruthy();
    expect(screen.getByText("+62 812 0000 0001")).toBeTruthy();
    // Email muncul di kartu daftar dan di rincian.
    expect(screen.getAllByText("budi@contoh.test").length).toBeGreaterThan(0);
  });

  it("tombol kirim email meneruskan alamat ke induk", async () => {
    const { onCompose } = setup();
    fireEvent.click(await screen.findByText("Budi Santoso"));
    fireEvent.click(screen.getByRole("button", { name: "Kirim email" }));
    expect(onCompose).toHaveBeenCalledWith("budi@contoh.test");
  });

  it("menolak isian kosong tanpa memanggil server", async () => {
    const { backend } = setup();
    fireEvent.click(await screen.findByRole("button", { name: /Kontak baru/i }));
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    expect(screen.getByRole("alert").textContent).toBe("Isi nama atau alamat email");
    expect(backend.saveContact).not.toHaveBeenCalled();
  });

  it("menyimpan sekali dengan isian yang benar", async () => {
    const { backend } = setup();
    fireEvent.click(await screen.findByRole("button", { name: /Kontak baru/i }));
    fireEvent.change(screen.getByLabelText("Nama"), { target: { value: "Rina" } });
    fireEvent.change(screen.getByLabelText("Email 1"), { target: { value: "rina@contoh.test" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await vi.waitFor(() => expect(backend.saveContact).toHaveBeenCalledTimes(1));
    const dikirim = (backend.saveContact as ReturnType<typeof vi.fn>).mock.calls[0][0];
    expect(dikirim.name).toBe("Rina");
    expect(dikirim.emails[0].value).toBe("rina@contoh.test");
  });

  it("menampilkan galat dari server", async () => {
    const { backend } = setup({ saveContact: vi.fn(async () => { throw "Server menolak (invalidProperties)"; }) });
    fireEvent.click(await screen.findByRole("button", { name: /Kontak baru/i }));
    fireEvent.change(screen.getByLabelText("Nama"), { target: { value: "Rina" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await vi.waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Server menolak (invalidProperties)"));
    expect(backend.saveContact).toHaveBeenCalled();
  });

  it("hapus butuh dua klik", async () => {
    const { backend } = setup();
    fireEvent.click(await screen.findByText("Budi Santoso"));
    fireEvent.click(screen.getByRole("button", { name: /Hapus$/ }));
    expect(backend.deleteContact).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));
    await vi.waitFor(() => expect(backend.deleteContact).toHaveBeenCalledWith("k1"));
  });
});
