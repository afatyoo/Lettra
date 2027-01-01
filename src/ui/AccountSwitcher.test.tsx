import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend } from "../data/backend";
import { AccountSwitcher } from "./AccountSwitcher";
import { nextAfterLogout } from "./accountFlow";

function setup(over: Partial<Backend> = {}, collapsed = false) {
  const backend = {
    account: "budi@contoh.test",
    live: true,
    accounts: vi.fn(async () => [
      { email: "budi@contoh.test", server: "https://a.test", unread: 2, current: true },
      { email: "sari@contoh.test", server: "https://b.test", unread: 5, current: false },
    ]),
    switchAccount: vi.fn(async (email: string) => ({ email, server: "https://b.test" })),
    addAccount: vi.fn(async (email: string) => ({ email, server: "https://c.test" })),
    subscribeAccounts: vi.fn(() => () => {}),
    ...over,
  } as unknown as Backend;
  const onAccount = vi.fn();
  const onManage = vi.fn();
  render(<AccountSwitcher backend={backend} collapsed={collapsed} onAccount={onAccount} onManage={onManage} />);
  return { backend, onAccount, onManage };
}

describe("AccountSwitcher", () => {
  it("menampilkan akun aktif dan jumlah belum dibaca akun lain", async () => {
    setup();
    expect(screen.getByRole("button", { name: "Akun budi@contoh.test" })).toBeTruthy();
    expect(await screen.findByLabelText("5 belum dibaca di akun lain")).toBeTruthy();
  });

  it("menu mendaftar semua akun dengan badge dan tanda pada akun aktif", async () => {
    setup();
    fireEvent.click(screen.getByRole("button", { name: "Akun budi@contoh.test" }));
    const menu = await screen.findByRole("menu", { name: "Akun" });
    const items = await waitFor(() => {
      const list = menu.querySelectorAll('[role="menuitem"]');
      expect(list.length).toBe(4);
      return list;
    });
    expect(items[0].textContent).toContain("budi@contoh.test");
    expect(items[0].textContent).toContain("2");
    expect(items[0].querySelector('[aria-label="Akun aktif"]')).not.toBeNull();
    expect(items[1].textContent).toContain("sari@contoh.test");
    expect(items[1].querySelector('[aria-label="Akun aktif"]')).toBeNull();
    expect(items[2].textContent).toContain("Tambah akun…");
    expect(items[3].textContent).toContain("Kelola akun…");
  });

  it("memilih akun lain memanggil switchAccount lalu memberi akun barunya", async () => {
    const { backend, onAccount } = setup();
    fireEvent.click(screen.getByRole("button", { name: "Akun budi@contoh.test" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: /sari@contoh.test/ }));
    await waitFor(() => expect(onAccount).toHaveBeenCalledWith({ email: "sari@contoh.test", server: "https://b.test" }));
    expect(backend.switchAccount).toHaveBeenCalledWith("sari@contoh.test");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("memilih akun yang sedang aktif tidak memanggil server", async () => {
    const { backend } = setup();
    fireEvent.click(screen.getByRole("button", { name: "Akun budi@contoh.test" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: /budi@contoh.test/ }));
    expect(backend.switchAccount).not.toHaveBeenCalled();
  });

  it("Esc menutup menu", async () => {
    setup();
    fireEvent.click(screen.getByRole("button", { name: "Akun budi@contoh.test" }));
    await screen.findByRole("menu");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("Tambah akun membuka dialog, Esc menutupnya, dan masuk memberi akun baru", async () => {
    const { backend, onAccount } = setup();
    fireEvent.click(screen.getByRole("button", { name: "Akun budi@contoh.test" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: /Tambah akun/ }));
    expect(screen.getByRole("dialog", { name: "Tambah akun" })).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Tambah akun" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Akun budi@contoh.test" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: /Tambah akun/ }));
    fireEvent.change(screen.getByPlaceholderText("nama@perusahaan.co.id"), { target: { value: "rina@contoh.test" } });
    fireEvent.click(screen.getByRole("button", { name: "Masuk" }));
    await waitFor(() => expect(onAccount).toHaveBeenCalledWith({ email: "rina@contoh.test", server: "https://c.test" }));
    expect(backend.addAccount).toHaveBeenCalledWith("rina@contoh.test", undefined);
  });

  it("Tambah akun menolak email kosong tanpa ke server dan menampilkan galat dari server", async () => {
    const { backend } = setup({ addAccount: vi.fn(async () => { throw "Akun ini sudah masuk."; }) });
    fireEvent.click(screen.getByRole("button", { name: "Akun budi@contoh.test" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: /Tambah akun/ }));
    fireEvent.click(screen.getByRole("button", { name: "Masuk" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Isi alamat email yang benar.");
    expect(backend.addAccount).not.toHaveBeenCalled();
    fireEvent.change(screen.getByPlaceholderText("nama@perusahaan.co.id"), { target: { value: "budi@contoh.test" } });
    fireEvent.click(screen.getByRole("button", { name: "Masuk" }));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Akun ini sudah masuk."));
  });

  it("Kelola akun membuka pengaturan akun", async () => {
    const { onManage } = setup();
    fireEvent.click(screen.getByRole("button", { name: "Akun budi@contoh.test" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: /Kelola akun/ }));
    expect(onManage).toHaveBeenCalledTimes(1);
  });

  it("sidebar diciutkan hanya menampilkan avatar", () => {
    setup({}, true);
    const tombol = screen.getByRole("button", { name: "Akun budi@contoh.test" });
    expect(tombol.querySelector(".avatar")).not.toBeNull();
    expect(tombol.querySelector(".account-email")).toBeNull();
  });
});

describe("nextAfterLogout", () => {
  it("tanpa akun tersisa kembali ke layar masuk", () => {
    expect(nextAfterLogout(null, true)).toBeNull();
    expect(nextAfterLogout(null, false)).toBeNull();
  });

  it("dengan akun tersisa pindah ke akun itu, tetap di mode yang sama", () => {
    const live = nextAfterLogout({ email: "sari@contoh.test", server: "https://b.test" }, true);
    expect(live?.account).toBe("sari@contoh.test");
    expect(live?.live).toBe(true);
    const demo = nextAfterLogout({ email: "kerja@contoh.test", server: "Mode contoh" }, false);
    expect(demo?.account).toBe("kerja@contoh.test");
    expect(demo?.live).toBe(false);
  });

  it("akun IMAP, POP3, atau Exchange bisa ditambah selagi sudah ada akun", async () => {
    setup();
    fireEvent.click(screen.getByRole("button", { name: "Akun budi@contoh.test" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Tambah akun…" }));
    fireEvent.change(screen.getByLabelText("Email"), { target: { value: "ani@kantor.test" } });
    fireEvent.click(screen.getByRole("button", { name: "Exchange" }));
    expect(screen.getByRole("dialog", { name: "Tambah akun" })).toBeTruthy();
    expect((screen.getByLabelText("Alamat email") as HTMLInputElement).value).toBe("ani@kantor.test");
    fireEvent.click(screen.getByRole("button", { name: "Kembali" }));
    expect(screen.getByLabelText("Server")).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});
