import { describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { Backend } from "../data/backend";
import { dayToUtc } from "./schedule";
import { SettingsDialog } from "./SettingsDialog";
import { SignatureEditor } from "./SignatureEditor";

function setup(over: Partial<Backend> = {}) {
  const backend = {
    account: "budi@contoh.test",
    server: "https://mail.contoh.test",
    live: true,
    setSetting: vi.fn(async () => {}),
    version: vi.fn(async () => "0.1.0"),
    openNotificationSettings: vi.fn(async () => {}),
    notificationPermission: vi.fn(async () => null),
    openLink: vi.fn(async () => {}),
    accounts: vi.fn(async () => [
      { email: "budi@contoh.test", server: "https://mail.contoh.test", unread: 2, current: true },
      { email: "sari@contoh.test", server: "https://mail.lain.test", unread: 0, current: false },
    ]),
    removeAccount: vi.fn(async (email: string) => (email === "budi@contoh.test" ? { email: "sari@contoh.test", server: "https://mail.lain.test" } : { email: "budi@contoh.test", server: "https://mail.contoh.test" })),
    ...over,
  } as unknown as Backend;
  const props = { backend, signature: "Salam", onSignatureSaved: vi.fn(), onAccount: vi.fn(), onClose: vi.fn() };
  render(<SettingsDialog {...props} />);
  return { ...props, backend };
}

describe("SettingsDialog", () => {
  it("mengganti bahasa antarmuka dari tab Umum", async () => {
    setup();
    fireEvent.change(screen.getByLabelText("Bahasa"), { target: { value: "en" } });
    expect(await screen.findByRole("dialog", { name: "Settings" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "General" })).toBeTruthy();
    expect((screen.getByLabelText("Language") as HTMLSelectElement).value).toBe("en");
    fireEvent.change(screen.getByLabelText("Language"), { target: { value: "id" } });
    expect(await screen.findByRole("dialog", { name: "Pengaturan" })).toBeTruthy();
  });

  it("mulai saat login menampilkan status sistem dan kembali bila gagal diubah", async () => {
    const autostartSet = vi.fn(async () => { throw new Error("ditolak sistem"); });
    setup({ autostartGet: vi.fn(async () => true), autostartSet });
    const kotak = screen.getByLabelText("Mulai saat login") as HTMLInputElement;
    await waitFor(() => expect(kotak.checked).toBe(true));
    fireEvent.click(kotak);
    await screen.findByRole("alert");
    expect(autostartSet).toHaveBeenCalledWith(false);
    expect(kotak.checked).toBe(true);
  });

  it("berupa dialog di tengah dengan daftar bagian standar", () => {
    setup();
    const dialog = screen.getByRole("dialog", { name: "Pengaturan" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    for (const name of ["Umum", "Akun", "Tanda tangan", "Notifikasi", "Tentang"]) {
      expect(screen.getByRole("tab", { name })).toBeTruthy();
    }
    // Umum adalah tab pertama dan terbuka lebih dulu.
    expect(screen.getAllByRole("tab")[0].textContent).toContain("Umum");
    expect(screen.getByRole("tab", { name: "Umum" }).getAttribute("aria-selected")).toBe("true");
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

  it("tab Akun menampilkan semua akun dengan server dan menandai yang aktif", async () => {
    setup();
    fireEvent.click(screen.getByRole("tab", { name: "Akun" }));
    expect(await screen.findByText("sari@contoh.test")).toBeTruthy();
    expect(screen.getByText("https://mail.contoh.test")).toBeTruthy();
    expect(screen.getByText("https://mail.lain.test")).toBeTruthy();
    expect(screen.getByText("budi@contoh.test").querySelector(".tag-current")?.textContent).toBe("Aktif");
    expect(screen.getByText("sari@contoh.test").querySelector(".tag-current")).toBeNull();
  });

  it("keluar dari akun aktif butuh dua langkah, menyebut akunnya, lalu memberi akun berikutnya", async () => {
    const { onAccount, backend } = setup();
    fireEvent.click(screen.getByRole("tab", { name: "Akun" }));
    fireEvent.click(await screen.findByRole("button", { name: "Keluar dari budi@contoh.test" }));
    expect(backend.removeAccount).not.toHaveBeenCalled();
    expect(screen.getByText(/Keluar dari budi@contoh.test\?/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Ya, keluar/ }));
    await waitFor(() => expect(onAccount).toHaveBeenCalledWith({ email: "sari@contoh.test", server: "https://mail.lain.test" }));
    expect(backend.removeAccount).toHaveBeenCalledWith("budi@contoh.test");
  });

  it("memperingatkan email yang belum terkirim dan yang terjadwal sebelum akun dikeluarkan", async () => {
    const unsent = vi.fn(async (email: string) => (email === "sari@contoh.test" ? { total: 3, scheduled: 2 } : { total: 0, scheduled: 0 }));
    setup({ unsent });
    fireEvent.click(screen.getByRole("tab", { name: "Akun" }));
    fireEvent.click(await screen.findByRole("button", { name: "Keluar dari sari@contoh.test" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("3 email di Kotak Keluar");
    expect(alert.textContent).toContain("2 di antaranya terjadwal");
    fireEvent.click(screen.getByRole("button", { name: "Batal" }));
    fireEvent.click(screen.getByRole("button", { name: "Keluar dari budi@contoh.test" }));
    await waitFor(() => expect(unsent).toHaveBeenCalledWith("budi@contoh.test"));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keluar dari akun lain tidak mengganti akun aktif dan memuat ulang daftar", async () => {
    const { onAccount, backend } = setup();
    fireEvent.click(screen.getByRole("tab", { name: "Akun" }));
    fireEvent.click(await screen.findByRole("button", { name: "Keluar dari sari@contoh.test" }));
    fireEvent.click(screen.getByRole("button", { name: /Ya, keluar/ }));
    await waitFor(() => expect(backend.removeAccount).toHaveBeenCalledWith("sari@contoh.test"));
    await waitFor(() => expect(backend.accounts).toHaveBeenCalledTimes(2));
    expect(onAccount).not.toHaveBeenCalled();
  });

  it("bisa dibuka langsung di tab Akun", async () => {
    const backend = { account: "budi@contoh.test", live: true, version: vi.fn(async () => ""), accounts: vi.fn(async () => []) } as unknown as Backend;
    render(<SettingsDialog backend={backend} signature="" initialSection="akun" onSignatureSaved={vi.fn()} onAccount={vi.fn()} onClose={vi.fn()} />);
    expect(screen.getByRole("tab", { name: "Akun" }).getAttribute("aria-selected")).toBe("true");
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

  it("izin notifikasi yang mati diberitahukan, yang belum ditanya bisa diminta", async () => {
    let state = "denied";
    const notificationPermission = vi.fn(async (_ask: boolean) => state as "denied");
    setup({ notificationPermission });
    fireEvent.click(screen.getByRole("tab", { name: "Notifikasi" }));
    expect((await screen.findByRole("status")).textContent).toMatch(/dimatikan di pengaturan macOS/);
    expect(screen.queryByRole("button", { name: "Izinkan notifikasi" })).toBeNull();
    state = "unasked";
    fireEvent.click(await screen.findByRole("button", { name: "Izinkan notifikasi" }, { timeout: 3000 }));
    expect(notificationPermission).toHaveBeenLastCalledWith(true);
    state = "allowed";
    expect(await screen.findByText("Notifikasi diizinkan.", {}, { timeout: 3000 })).toBeTruthy();
  });

  it("tombol notifikasi mati di mode contoh, dengan keterangan", () => {
    setup({ live: false });
    fireEvent.click(screen.getByRole("tab", { name: "Notifikasi" }));
    expect((screen.getByRole("button", { name: /Buka pengaturan notifikasi/ }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText("Tidak tersedia di mode contoh.")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("Tentang menampilkan versi, lisensi, dan tautan repo", async () => {
    const { backend } = setup();
    fireEvent.click(screen.getByRole("tab", { name: "Tentang" }));
    expect(await screen.findByText(/0\.1\.0/)).toBeTruthy();
    expect(screen.getByText(/MIT/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /github\.com\/afatyoo\/Lettra/ }));
    expect(backend.openLink).toHaveBeenCalledWith("https://github.com/afatyoo/Lettra");
  });

  it("tab balasan otomatis hanya muncul kalau server mendukung", () => {
    setup({ capabilities: vi.fn(async () => ({ contacts: true, calendars: true, vacation: false })) });
    expect(screen.queryByRole("tab", { name: "Balasan otomatis" })).toBeNull();
  });

  it("memuat dan menyimpan balasan otomatis", async () => {
    const vacation = vi.fn(async () => ({ enabled: true, fromDate: "2026-12-20T00:00:00Z", toDate: "2026-12-31T23:59:59Z", subject: "Cuti", textBody: "Kembali Januari" }));
    const setVacation = vi.fn(async () => {});
    setup({ capabilities: vi.fn(async () => ({ contacts: true, calendars: true, vacation: true })), vacation, setVacation });
    fireEvent.click(await screen.findByRole("tab", { name: "Balasan otomatis" }));
    await waitFor(() => expect(screen.getByLabelText("Subjek")).toHaveProperty("value", "Cuti"));
    expect(screen.getByLabelText("Mulai")).toHaveProperty("value", "2026-12-20");
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await waitFor(() => expect(setVacation).toHaveBeenCalledTimes(1));
    const dikirim = (setVacation as ReturnType<typeof vi.fn>).mock.calls[0][0];
    expect(dikirim.enabled).toBe(true);
    // Hari dari versi lama tetap sama, batasnya sekarang waktu setempat.
    expect(dikirim.fromDate).toBe(dayToUtc("2026-12-20", false));
    expect(dikirim.toDate).toBe(dayToUtc("2026-12-31", true));
    expect(await screen.findByRole("status")).toHaveProperty("textContent", "Tersimpan");
  });

  it("menampilkan galat saat menyimpan balasan otomatis gagal", async () => {
    setup({
      capabilities: vi.fn(async () => ({ contacts: true, calendars: true, vacation: true })),
      vacation: vi.fn(async () => ({ enabled: false, fromDate: null, toDate: null, subject: "", textBody: "" })),
      setVacation: vi.fn(async () => { throw "Server menolak balasan otomatis"; }),
    });
    fireEvent.click(await screen.findByRole("tab", { name: "Balasan otomatis" }));
    await waitFor(() => expect(screen.getByLabelText("Subjek")).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Server menolak balasan otomatis"));
  });

  const kapSieve = vi.fn(async () => ({ contacts: true, calendars: true, vacation: false }));

  it("tab Aturan memuat aturan dari server dan daftar folder saat dibuka", async () => {
    const aturan = [
      { id: "r1", name: "Buletin ke folder Proyek", enabled: true, matchAll: true, conditions: [{ field: "from", op: "contains", value: "buletin" }], actions: [{ kind: "moveTo", folder: "Proyek" }], stop: false },
      { id: "r2", name: "Tandai dibaca", enabled: false, matchAll: true, conditions: [{ field: "hasAttachment" }], actions: [{ kind: "markRead" }], stop: false },
    ];
    const sieveGet = vi.fn(async () => ({ rules: aturan, editable: true, otherActive: null, raw: null }));
    const snapshot = vi.fn(async () => ({ folders: [{ id: "f1", name: "Proyek", role: null, unread: 0, total: 0 }], emails: [], outbox: [], addresses: [] }));
    const labelList = vi.fn(async () => [{ id: "proyek", name: "Proyek", color: "#4f6bed" }]);
    setup({ capabilities: kapSieve, sieveGet, snapshot, labelList } as unknown as Partial<Backend>);
    fireEvent.click(await screen.findByRole("tab", { name: "Aturan" }));
    expect(await screen.findByText("Buletin ke folder Proyek")).toBeTruthy();
    expect(screen.getByText("Tandai dibaca")).toBeTruthy();
    expect(screen.queryByText("Belum ada aturan.")).toBeNull();
    expect(sieveGet).toHaveBeenCalledTimes(1);
    expect(snapshot).toHaveBeenCalled();
    expect(labelList).toHaveBeenCalled();
  });

  it("aturan akun POP3 berjalan di komputer ini, tanpa pindah folder, dan tanpa tab Penyimpanan", async () => {
    const capabilities = vi.fn(async () => ({ contacts: false, calendars: false, vacation: false, quota: false, pimLocal: true }));
    const sieveGet = vi.fn(async () => ({ rules: [], editable: true, otherActive: null, raw: null, local: true }));
    setup({ capabilities, sieveGet, snapshot: vi.fn(async () => ({ folders: [], emails: [], outbox: [], addresses: [] })), labelList: vi.fn(async () => []) } as unknown as Partial<Backend>);
    fireEvent.click(await screen.findByRole("tab", { name: "Aturan" }));
    expect(await screen.findByText(/hanya bekerja selama Lettra terbuka/)).toBeTruthy();
    expect(screen.queryByRole("tab", { name: "Penyimpanan" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Tambah aturan" }));
    fireEvent.click(screen.getByRole("button", { name: "Tambah tindakan" }));
    const kind = screen.getByLabelText("Jenis tindakan 1") as HTMLSelectElement;
    expect(kind.value).toBe("markRead");
    expect([...kind.options].map((o) => o.value)).not.toContain("moveTo");
  });

  it("tab Aturan menampilkan galat dari server", async () => {
    const sieveGet = vi.fn(async () => { throw "Server tidak terjangkau"; });
    setup({ capabilities: kapSieve, sieveGet, snapshot: vi.fn(async () => ({ folders: [], emails: [], outbox: [], addresses: [] })), labelList: vi.fn(async () => []) } as unknown as Partial<Backend>);
    fireEvent.click(await screen.findByRole("tab", { name: "Aturan" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Server tidak terjangkau");
  });

  it("tab Penyimpanan memuat kuota dan menampilkan pemakaiannya", async () => {
    const quota = vi.fn(async () => [{ used: 734003200, limit: 2147483648, name: "Akun" }]);
    setup({ quota } as unknown as Partial<Backend>);
    fireEvent.click(await screen.findByRole("tab", { name: "Penyimpanan" }));
    expect(await screen.findByText("700.0 MB dari 2.0 GB")).toBeTruthy();
    expect(screen.queryByText("Memuat…")).toBeNull();
    expect(quota).toHaveBeenCalledTimes(1);
  });

  it("tab Penyimpanan tanpa batas dan saat galat", async () => {
    const { unmount } = (() => { const p = setup({ quota: vi.fn(async () => []) } as unknown as Partial<Backend>); return { unmount: () => p }; })();
    fireEvent.click(await screen.findByRole("tab", { name: "Penyimpanan" }));
    expect(await screen.findByText("Server tidak melaporkan pemakaian penyimpanan.")).toBeTruthy();
    void unmount;
  });

  it("menampilkan pilihan yang tersimpan, bukan nilai bawaan", async () => {
    setup({ settings: vi.fn(async () => ({ theme: "light", density: "compact", syncMinutes: "15", notifyInboxOnly: "off" })) } as unknown as Partial<Backend>);
    await waitFor(() => expect((screen.getByLabelText("Tema") as HTMLSelectElement).value).toBe("light"));
    expect((screen.getByLabelText("Kepadatan") as HTMLSelectElement).value).toBe("compact");
    expect((screen.getByLabelText("Sinkronisasi") as HTMLSelectElement).value).toBe("15");
    expect((screen.getByLabelText("Hanya Kotak Masuk") as HTMLInputElement).checked).toBe(false);
    expect((screen.getByLabelText("Notifikasi email baru") as HTMLInputElement).checked).toBe(true);
  });

  it("ikut versi beta: mati dari awal, dan mengubahnya langsung memeriksa daftar yang tepat", async () => {
    const asked: unknown[] = [];
    vi.stubGlobal("__TAURI_INTERNALS__", { invoke: async (cmd: string, args: { beta?: boolean }) => {
      if (cmd === "updates_from_repo") return false;
      asked.push(args.beta);
      return args.beta ? { rid: 1, currentVersion: "0.1.2", version: "0.2.0-beta.1", rawJson: {} } : null;
    } });
    try {
      setup();
      fireEvent.click(screen.getByRole("tab", { name: "Tentang" }));
      const box = screen.getByRole("checkbox", { name: "Ikut versi beta" }) as HTMLInputElement;
      expect(box.checked).toBe(false);
      fireEvent.click(box);
      expect(await screen.findByText("Versi 0.2.0-beta.1 tersedia.")).toBeTruthy();
      fireEvent.click(box);
      expect(await screen.findByText("Lettra sudah versi terbaru.")).toBeTruthy();
      expect(screen.queryByText("Versi 0.2.0-beta.1 tersedia.")).toBeNull();
      expect(asked).toEqual([true, false]);
    } finally { vi.unstubAllGlobals(); localStorage.removeItem("lettra.updateBeta"); }
  });

  it("dipasang dari repo Linux: pilihan versi beta tidak ada", async () => {
    vi.stubGlobal("__TAURI_INTERNALS__", { invoke: async () => true });
    try {
      setup();
      fireEvent.click(screen.getByRole("tab", { name: "Tentang" }));
      expect(await screen.findByText(/pengelola paket sistem Anda/)).toBeTruthy();
      expect(screen.queryByRole("checkbox", { name: "Ikut versi beta" })).toBeNull();
    } finally { vi.unstubAllGlobals(); }
  });
});

describe("SettingsDialog, setelan yang benar-benar berlaku", () => {
  const ids = [{ id: "a", name: "Andi", email: "andi@x.test", textSignature: "" }, { id: "b", name: "Sales", email: "sales@x.test", textSignature: "" }];
  const lib = { list: [{ id: "s1", name: "Pribadi", text: "Andi" }, { id: "s2", name: "Sales", text: "Tim Sales" }, { id: "s3", name: "Lama", text: "x" }], newId: "s1", replyId: "s1", byIdentity: { b: { newId: "s2", replyId: "s3" } } };
  const tandaTangan = async (over: Record<string, unknown>) => {
    const setSetting = vi.fn(async (key: string, value: string) => { if (key === "signature" && value.length > 500) throw "Setelan paling banyak 500 karakter"; });
    const identityUpdate = vi.fn(async (..._x: string[]) => {});
    const props = setup({ setSetting, identityUpdate, settings: vi.fn(async () => ({ signatures: JSON.stringify(lib) })), identities: vi.fn(async () => ids), ...over } as unknown as Partial<Backend>);
    fireEvent.click(screen.getByRole("tab", { name: "Tanda tangan" }));
    await screen.findByLabelText("Nama pengirim");
    const simpan = async () => { fireEvent.click(screen.getByRole("button", { name: "Simpan" })); await screen.findByText("Tersimpan"); };
    const tersimpan = () => JSON.parse(setSetting.mock.calls.filter((c) => c[0] === "signatures").at(-1)![1]);
    return { ...props, setSetting, identityUpdate, simpan, tersimpan };
  };
  const daftar = async () => within(await screen.findByRole("listbox", { name: "Daftar tanda tangan" }));

  it("tanpa setelan tersimpan, layarnya sama dengan bawaan Rust", async () => {
    setup({ settings: vi.fn(async () => ({})) } as unknown as Partial<Backend>);
    await act(async () => {});
    expect((screen.getByLabelText("Sinkronisasi") as HTMLSelectElement).value).toBe("5");
    expect((screen.getByLabelText("Sembunyikan ke tray saat jendela ditutup") as HTMLInputElement).checked).toBe(false);
    expect((screen.getByLabelText("Notifikasi email baru") as HTMLInputElement).checked).toBe(true);
  });

  it("pengirim tepercaya terdaftar dan bisa dihapus", async () => {
    const trustSender = vi.fn(async () => []);
    setup({ trustedSenders: vi.fn(async () => ["toko@x.test"]), trustSender } as unknown as Partial<Backend>);
    fireEvent.click(screen.getByRole("tab", { name: "Privasi" }));
    expect(await screen.findByText("toko@x.test")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Hapus" }));
    expect(await screen.findByText("Belum ada pengirim tepercaya.")).toBeTruthy();
    expect(trustSender).toHaveBeenCalledWith("toko@x.test", false);
  });

  it("menambah atau menghapus tanda tangan tidak menghapus pilihan per identitas", async () => {
    const s = await tandaTangan({});
    await (await daftar()).findByRole("option", { name: "Lama" });
    fireEvent.click(screen.getByRole("button", { name: "Baru" }));
    await s.simpan();
    expect(s.tersimpan().byIdentity).toEqual(lib.byIdentity);
    fireEvent.click((await daftar()).getByRole("option", { name: "Lama" }));
    fireEvent.click(screen.getByRole("button", { name: "Hapus" }));
    await s.simpan();
    expect(s.tersimpan().byIdentity).toEqual({ b: { newId: "s2", replyId: null } });
  });

  it("tanda tangan panjang tersimpan utuh, salinan lamanya dipotong", async () => {
    const text = "Kerahasiaan. ".repeat(100);
    const s = await tandaTangan({ settings: vi.fn(async () => ({ signatures: JSON.stringify({ list: [{ id: "s", name: "K", text, html: `<b>${text}</b>` }], newId: "s", replyId: "s" }) })) });
    await (await daftar()).findByRole("option", { name: "K" });
    await s.simpan();
    expect(s.tersimpan().list[0].text).toBe(text);
    expect(s.setSetting.mock.calls.find((c) => c[0] === "signature")![1]).toHaveLength(500);
    expect(s.identityUpdate.mock.calls[0][2]).toHaveLength(1000);
    expect(s.onSignatureSaved).toHaveBeenCalled();
  });

  it("nama baru tetap setelah pindah identitas, dan tiap identitas mendapat tanda tangannya", async () => {
    const s = await tandaTangan({});
    await (await daftar()).findByRole("option", { name: "Lama" });
    const pilih = (v: string) => fireEvent.change(document.getElementById("sig-identity")!, { target: { value: v } });
    fireEvent.change(screen.getByLabelText("Nama pengirim"), { target: { value: "Andi Baru" } });
    await s.simpan();
    pilih("b");
    await s.simpan();
    expect(s.identityUpdate.mock.calls).toEqual([["a", "Andi Baru", "Andi"], ["b", "Sales", "Tim Sales"]]);
    pilih("a");
    expect((screen.getByLabelText("Nama pengirim") as HTMLInputElement).value).toBe("Andi Baru");
  });

  it("akun dengan satu identitas bisa mengisi dan mengosongkan nama pengirim", async () => {
    const s = await tandaTangan({ identities: vi.fn(async () => [{ id: "main", name: "", email: "andi@x.test", textSignature: "" }]) });
    await (await daftar()).findByRole("option", { name: "Lama" });
    await s.simpan();
    expect(s.identityUpdate).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("Nama pengirim"), { target: { value: "Andi" } });
    await s.simpan();
    fireEvent.change(screen.getByLabelText("Nama pengirim"), { target: { value: "" } });
    await s.simpan();
    expect(s.identityUpdate.mock.calls).toEqual([["main", "Andi", ""], ["main", "", ""]]);
  });

  const sieve = (over: Record<string, unknown>) => ({ capabilities: vi.fn(async () => ({ contacts: true, calendars: true, vacation: false })), snapshot: vi.fn(async () => ({ folders: [], emails: [], outbox: [], addresses: [] })), labelList: vi.fn(async () => []), ...over }) as unknown as Partial<Backend>;
  it("Esc di editor aturan tidak menutup Pengaturan", async () => {
    const { onClose } = setup(sieve({ sieveGet: vi.fn(async () => ({ rules: [], editable: true, otherActive: null, raw: null })) }));
    fireEvent.click(await screen.findByRole("tab", { name: "Aturan" }));
    fireEvent.click(await screen.findByRole("button", { name: "Tambah aturan" }));
    fireEvent.keyDown(screen.getByLabelText("Nama aturan"), { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Batal" }));
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("mengganti skrip buatan tempat lain ditanyakan dulu", async () => {
    const sieveSave = vi.fn(async () => {});
    setup(sieve({ sieveSave, sieveGet: vi.fn(async () => ({ rules: [], editable: false, otherActive: null, raw: "keep;" })) }));
    fireEvent.click(await screen.findByRole("tab", { name: "Aturan" }));
    fireEvent.click(await screen.findByRole("button", { name: "Ganti dengan aturan Lettra" }));
    expect(sieveSave).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Ya, ganti" }));
    await waitFor(() => expect(sieveSave).toHaveBeenCalledWith([], true));
  });

  it("tautan di tanda tangan: domain diberi https, yang salah diberi tahu", async () => {
    const exec = vi.fn();
    Object.defineProperty(document, "execCommand", { value: exec, configurable: true });
    const { container } = render(<SignatureEditor value="<b>Andi</b>" onChange={() => {}} />);
    const r = document.createRange();
    r.selectNodeContents(container.querySelector("[contenteditable]")!);
    window.getSelection()!.removeAllRanges();
    window.getSelection()!.addRange(r);
    Object.defineProperty(container.querySelector("[contenteditable]")!, "innerText", { value: "Andi" });
    fireEvent.click(screen.getByRole("button", { name: "Tautan" }));
    fireEvent.change(screen.getByLabelText("Alamat tautan"), { target: { value: "file:///etc" } });
    fireEvent.click(screen.getByRole("button", { name: "Sisipkan" }));
    expect(screen.getByRole("alert").textContent).toBe("Alamat tautan ini belum benar.");
    fireEvent.change(screen.getByLabelText("Alamat tautan"), { target: { value: "contoh.com" } });
    fireEvent.click(screen.getByRole("button", { name: "Sisipkan" }));
    expect(exec).toHaveBeenCalledWith("createLink", false, "https://contoh.com");
  });
});

describe("SettingsDialog, digambar ulang dan gagal menyimpan", () => {
  it("digambar ulang saat mengetik tidak memindahkan fokus", async () => {
    const p = setup();
    fireEvent.click(screen.getByRole("tab", { name: "Tanda tangan" }));
    const kotak = screen.getByLabelText("Isi tanda tangan");
    kotak.focus();
    cleanup();
    const { rerender } = render(<SettingsDialog {...p} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("tab", { name: "Tanda tangan" }));
    screen.getByLabelText("Isi tanda tangan").focus();
    rerender(<SettingsDialog {...p} onClose={() => {}} />);
    expect(document.activeElement).toBe(screen.getByLabelText("Isi tanda tangan"));
    await act(async () => {});
  });

  it("setelan yang gagal disimpan kembali ke nilai lama", async () => {
    setup({ settings: vi.fn(async () => ({ syncMinutes: "15", notifications: "on" })), setSetting: vi.fn(async () => { throw "gagal"; }) } as unknown as Partial<Backend>);
    const pilih = screen.getByLabelText("Sinkronisasi") as HTMLSelectElement;
    await waitFor(() => expect(pilih.value).toBe("15"));
    fireEvent.change(pilih, { target: { value: "0" } });
    await screen.findByRole("alert");
    expect(pilih.value).toBe("15");
    const kotak = screen.getByLabelText("Notifikasi email baru") as HTMLInputElement;
    fireEvent.click(kotak);
    await waitFor(() => expect(kotak.checked).toBe(true));
  });

  it("galat kuota hilang setelah berhasil dimuat ulang", async () => {
    let gagal = true;
    setup({ quota: vi.fn(async () => { if (gagal) throw "putus"; return [{ name: "Email", used: 1, limit: 10 }]; }) } as unknown as Partial<Backend>);
    fireEvent.click(await screen.findByRole("tab", { name: "Penyimpanan" }));
    await screen.findByText("putus");
    gagal = false;
    fireEvent.click(screen.getByRole("tab", { name: "Umum" }));
    fireEvent.click(screen.getByRole("tab", { name: "Penyimpanan" }));
    await waitFor(() => expect(screen.queryByText("putus")).toBeNull());
  });
});
