import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { Login } from "./Login";
import { setLang } from "../i18n";

const noop = async () => {};

describe("Login", () => {
  it("menampilkan judul dan tombol masuk", () => {
    render(<Login onLogin={noop} onDemo={() => {}} />);
    expect(screen.getByRole("heading", { name: /Masuk ke Lettra/i })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Masuk$/ })).toBeTruthy();
  });

  it("menolak alamat email kosong", async () => {
    const onLogin = vi.fn(noop);
    render(<Login onLogin={onLogin} onDemo={() => {}} />);
    fireEvent.change(screen.getByPlaceholderText("nama@perusahaan.co.id"), { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: /^Masuk$/ }));
    expect(await screen.findByRole("alert")).toHaveProperty("textContent", "Masukkan alamat email yang valid.");
    expect(onLogin).not.toHaveBeenCalled();
  });

  it("meneruskan email dan alamat server ke onLogin", async () => {
    const onLogin = vi.fn(noop);
    render(<Login onLogin={onLogin} onDemo={() => {}} />);
    fireEvent.change(screen.getByPlaceholderText("nama@perusahaan.co.id"), { target: { value: "budi@contoh.test" } });
    const server = screen.getByPlaceholderText("https://mail.perusahaan.co.id");
    fireEvent.change(server, { target: { value: "https://mail.contoh.test" } });
    fireEvent.click(screen.getByRole("button", { name: /^Masuk$/ }));
    await vi.waitFor(() => expect(onLogin).toHaveBeenCalledWith("budi@contoh.test", "https://mail.contoh.test"));
  });

  it("menampilkan pesan galat dari pemanggil", () => {
    render(<Login onLogin={noop} onDemo={() => {}} initialError="Server tidak menjawab" />);
    expect(screen.getByRole("alert").textContent).toBe("Server tidak menjawab");
  });

  it("memanggil onDemo saat data contoh dipilih", () => {
    const onDemo = vi.fn();
    render(<Login onLogin={noop} onDemo={onDemo} />);
    fireEvent.click(screen.getByRole("button", { name: /Lihat dengan data contoh/i }));
    expect(onDemo).toHaveBeenCalled();
  });

  it("menampilkan galat kalau onLogin gagal", async () => {
    const onLogin = vi.fn(async () => { throw "Login dibatalkan"; });
    render(<Login onLogin={onLogin} onDemo={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: /^Masuk$/ }));
    await vi.waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Login dibatalkan"));
  });

  it("bahasa bisa diganti sebelum masuk", () => {
    render(<Login onLogin={noop} onDemo={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "English" }));
    expect(screen.getByRole("heading", { name: /Sign in to Lettra/i })).toBeTruthy();
    expect(screen.getByRole("button", { name: "English" }).getAttribute("aria-pressed")).toBe("true");
    setLang("id");
  });
});
