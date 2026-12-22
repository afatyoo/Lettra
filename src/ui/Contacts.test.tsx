import { describe, expect, it, vi } from "vitest";
import { cleanup, act, fireEvent, render, screen } from "@testing-library/react";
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
    duplicates: vi.fn(async () => []),
    importVcf: vi.fn(async () => ({ created: 2, skipped: 1 })),
    exportVcf: vi.fn(async () => "BEGIN:VCARD\r\nEND:VCARD\r\nBEGIN:VCARD\r\nEND:VCARD\r\n"),
    mergeContacts: vi.fn(async () => kontak[0]),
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
    expect(backend.contacts).not.toHaveBeenCalledWith("sari", "individual");
    await act(async () => { await vi.advanceTimersByTimeAsync(250); });
    expect(backend.contacts).toHaveBeenCalledWith("sari", "individual");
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

  it("impor vCard mengirim base64 dan menampilkan hasil", async () => {
    const { backend } = setup();
    await screen.findByText("Budi Santoso");
    const file = new File(["BEGIN:VCARD"], "k.vcf", { type: "text/vcard" });
    fireEvent.change(screen.getByTestId("vcf-input"), { target: { files: [file] } });
    await vi.waitFor(() => expect(backend.importVcf).toHaveBeenCalledWith(btoa("BEGIN:VCARD")));
    expect(await screen.findByText("2 kontak diimpor, 1 dilewati.")).toBeTruthy();
  });

  it("ekspor vCard membuat unduhan kontak.vcf", async () => {
    const created = vi.fn(() => "blob:x");
    const revoke = vi.fn();
    Object.assign(URL, { createObjectURL: created, revokeObjectURL: revoke });
    const klik = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    setup();
    await screen.findByText("Budi Santoso");
    fireEvent.click(screen.getByRole("button", { name: "Ekspor vCard" }));
    expect(await screen.findByText("2 kontak diekspor ke kontak.vcf.")).toBeTruthy();
    expect(created).toHaveBeenCalled();
    expect(klik).toHaveBeenCalled();
    klik.mockRestore();
  });

  it("tab Grup memuat grup dan tombol Grup baru", async () => {
    const { backend } = setup();
    await screen.findByText("Budi Santoso");
    fireEvent.click(screen.getByRole("button", { name: "Grup" }));
    await vi.waitFor(() => expect(backend.contacts).toHaveBeenCalledWith("", "group"));
    expect(screen.getByRole("button", { name: /Grup baru/ })).toBeTruthy();
  });

  it("lencana jumlah duplikat dan dialog gabung", async () => {
    setup({ duplicates: vi.fn(async () => [[kontak[0], { ...kontak[0], id: "k3", name: "Budi S." }]]) });
    const tombol = await screen.findByRole("button", { name: "Gabungkan duplikat (1)" });
    fireEvent.click(tombol);
    expect(screen.getByRole("dialog", { name: "Gabungkan duplikat" })).toBeTruthy();
  });

  it("tidak ada lagi catatan wajib tersambung", async () => {
    setup();
    await screen.findByText("Budi Santoso");
    fireEvent.click(screen.getByRole("button", { name: /Kontak baru/i }));
    expect(document.body.textContent).not.toMatch(/butuh koneksi|perlu tersambung|harus online/i);
  });

  it("hanya baca: bisa kirim email dan ekspor, tidak bisa mengubah", async () => {
    const { backend } = setup();
    cleanup();
    render(<Contacts backend={backend} readOnly onCompose={vi.fn()} />);
    fireEvent.click(await screen.findByText("Budi Santoso"));
    expect(await screen.findByText("Hanya bisa dibaca")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Ekspor vCard" })).toBeTruthy();
    for (const name of [/Kontak baru/, "Impor vCard", /Gabungkan/, /^Ubah$/, /Hapus$/]) expect(screen.queryByRole("button", { name })).toBeNull();
  });

  it("kontak dari buku alamat terkunci tidak bisa diubah, yang lain bisa", async () => {
    setup({ contacts: vi.fn(async () => [kontak[0], { ...kontak[1], readOnly: true }]) });
    fireEvent.click(await screen.findByText("Sari Wijaya"));
    expect(await screen.findByText("Hanya bisa dibaca")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Ubah" })).toBeNull();
    fireEvent.click(screen.getByText("Budi Santoso"));
    expect(await screen.findByRole("button", { name: "Ubah" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Kontak baru/ })).toBeTruthy();
  });

  it("grup yang terkunci tidak bisa diubah", async () => {
    setup({ contacts: vi.fn(async (_q: string, kind?: string) => kind !== "group" ? [] : [{ id: "g1", name: "Tim", emails: [], phones: [], organization: "", addressBookId: "b", kind: "group", members: [], readOnly: true }]) });
    fireEvent.click(await screen.findByRole("button", { name: "Grup" }));
    fireEvent.click(await screen.findByText("Tim"));
    expect(await screen.findByText("Hanya bisa dibaca")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Ubah" })).toBeNull();
  });
});
