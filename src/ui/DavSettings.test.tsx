import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, DavStatus } from "../data/backend";
import { DavSettings } from "./DavSettings";

const kosong: DavStatus = { calendar: null, contacts: null, url: null, username: null, ask: null, refused: false };
const ada: DavStatus = { ...kosong, calendar: "https://dav.contoh.test/cal/", contacts: "https://dav.contoh.test/card/" };

function setup(status: DavStatus | null, over: Partial<Backend> = {}) {
  const backend = { davStatus: vi.fn(async () => status), davConfigure: vi.fn(async () => ada), davAllow: vi.fn(async () => ada), ...over } as unknown as Backend;
  render(<DavSettings backend={backend} account="budi@contoh.test" />);
  return backend;
}

describe("DavSettings", () => {
  it("tidak muncul untuk akun selain IMAP", async () => {
    const b = setup(null);
    await waitFor(() => expect(b.davStatus).toHaveBeenCalled());
    expect(screen.queryByText("Kalender dan kontak")).toBeNull();
  });

  it("meminta izin sebelum memakai host lain, dan menyebut hostnya", async () => {
    const b = setup({ ...kosong, ask: "https://dav.lain.test/x" });
    expect(await screen.findByText(/Password akun ini akan dikirim ke sana/)).toBeTruthy();
    expect(b.davAllow).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Izinkan dav.lain.test" }));
    expect(await screen.findByText("Kalender: dav.contoh.test")).toBeTruthy();
    expect(b.davAllow).toHaveBeenCalledWith("https://dav.lain.test/x");
  });

  it("alamat manual dengan password terpisah", async () => {
    const b = setup({ ...kosong, refused: true });
    expect(await screen.findByText(/password aplikasi/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Atur server" }));
    expect(screen.queryByLabelText("Password")).toBeNull();
    fireEvent.change(screen.getByLabelText("Alamat server"), { target: { value: "dav.contoh.test" } });
    fireEvent.change(screen.getByLabelText("Nama pengguna"), { target: { value: "budi" } });
    fireEvent.change(screen.getByLabelText("Password"), { target: { value: "uji" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan dan sambungkan" }));
    await waitFor(() => expect(b.davConfigure).toHaveBeenCalledWith("dav.contoh.test", "budi", "uji"));
    expect(await screen.findByRole("button", { name: "Ubah server" })).toBeTruthy();
  });

  it("tidak ketemu dikatakan jelas, bukan diam", async () => {
    const davConfigure = vi.fn(async (url: string) => ({ ...kosong, url: url || null }));
    setup(kosong, { davConfigure } as unknown as Partial<Backend>);
    fireEvent.click(await screen.findByRole("button", { name: "Atur server" }));
    fireEvent.click(screen.getByRole("button", { name: "Simpan dan sambungkan" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Isi alamat servernya");
    fireEvent.change(screen.getByLabelText("Alamat server"), { target: { value: "salah.contoh.test" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan dan sambungkan" }));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("di alamat itu"));
  });

  it("kegagalan tampil dan isian tetap ada", async () => {
    setup(kosong, { davConfigure: vi.fn(async () => { throw "Alamat server harus memakai https"; }) } as unknown as Partial<Backend>);
    fireEvent.click(await screen.findByRole("button", { name: "Atur server" }));
    fireEvent.change(screen.getByLabelText("Alamat server"), { target: { value: "http://x.test" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan dan sambungkan" }));
    expect((await screen.findByRole("alert")).textContent).toContain("https");
    expect((screen.getByLabelText("Alamat server") as HTMLInputElement).value).toBe("http://x.test");
  });
});
