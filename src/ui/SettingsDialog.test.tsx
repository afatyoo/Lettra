import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { Backend } from "../data/backend";
import { SettingsDialog } from "./SettingsDialog";

function setup(over: Partial<Backend> = {}) {
  const backend = {
    account: "budi@contoh.test",
    server: "https://mail.contoh.test",
    live: true,
    setSetting: vi.fn(async () => {}),
    version: vi.fn(async () => "0.1.0"),
    openNotificationSettings: vi.fn(async () => {}),
    openLink: vi.fn(async () => {}),
    ...over,
  } as unknown as Backend;
  const props = { backend, signature: "Salam", onSignatureSaved: vi.fn(), onLogout: vi.fn(), onClose: vi.fn() };
  render(<SettingsDialog {...props} />);
  return props;
}

describe("SettingsDialog", () => {
  it("berupa dialog di tengah dengan daftar bagian standar", () => {
    setup();
    const dialog = screen.getByRole("dialog", { name: "Pengaturan" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    for (const name of ["Akun", "Tanda tangan", "Notifikasi", "Tentang"]) {
      expect(screen.getByRole("tab", { name })).toBeTruthy();
    }
    expect(screen.getByRole("tab", { name: "Akun" }).getAttribute("aria-selected")).toBe("true");
  });

  it("menutup dengan Esc, tombol tutup, dan klik di luar dialog", () => {
    const { onClose } = setup();
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.click(screen.getByRole("button", { name: "Tutup" }));
    fireEvent.click(screen.getByTestId("settings-overlay"));
    expect(onClose).toHaveBeenCalledTimes(3);
  });

  it("klik di dalam dialog tidak menutupnya", () => {
    const { onClose } = setup();
    fireEvent.click(screen.getByRole("dialog"));
    expect(onClose).not.toHaveBeenCalled();
  });

  it("menampilkan akun dan server", () => {
    setup();
    expect(screen.getByText("budi@contoh.test")).toBeTruthy();
    expect(screen.getByText("https://mail.contoh.test")).toBeTruthy();
  });

  it("keluar butuh dua langkah", () => {
    const { onLogout } = setup();
    fireEvent.click(screen.getByRole("button", { name: "Keluar" }));
    expect(onLogout).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /Ya, keluar/ }));
    expect(onLogout).toHaveBeenCalledTimes(1);
  });

  it("menyimpan tanda tangan dan memberi tahu pemanggil", async () => {
    const { backend, onSignatureSaved } = setup();
    fireEvent.click(screen.getByRole("tab", { name: "Tanda tangan" }));
    const box = screen.getByLabelText("Isi tanda tangan") as HTMLTextAreaElement;
    expect(box.value).toBe("Salam");
    fireEvent.change(box, { target: { value: "Budi\nKantor" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await vi.waitFor(() => expect(onSignatureSaved).toHaveBeenCalledWith("Budi\nKantor"));
    expect(backend.setSetting).toHaveBeenCalledWith("signature", "Budi\nKantor");
  });

  it("membatasi tanda tangan 500 karakter", () => {
    setup();
    fireEvent.click(screen.getByRole("tab", { name: "Tanda tangan" }));
    expect((screen.getByLabelText("Isi tanda tangan") as HTMLTextAreaElement).maxLength).toBe(500);
  });

  it("pesan gagal simpan muncul di dialog", async () => {
    setup({ setSetting: vi.fn(async () => { throw "Database penuh"; }) });
    fireEvent.click(screen.getByRole("tab", { name: "Tanda tangan" }));
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Database penuh");
  });

  it("tombol notifikasi membuka pengaturan sistem", () => {
    const { backend } = setup();
    fireEvent.click(screen.getByRole("tab", { name: "Notifikasi" }));
    fireEvent.click(screen.getByRole("button", { name: /Buka pengaturan notifikasi/ }));
    expect(backend.openNotificationSettings).toHaveBeenCalled();
  });

  it("Tentang menampilkan versi, lisensi, dan tautan repo", async () => {
    const { backend } = setup();
    fireEvent.click(screen.getByRole("tab", { name: "Tentang" }));
    expect(await screen.findByText(/0\.1\.0/)).toBeTruthy();
    expect(screen.getByText(/MIT/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /github\.com\/afatyoo\/Lettra/ }));
    expect(backend.openLink).toHaveBeenCalledWith("https://github.com/afatyoo/Lettra");
  });
});
