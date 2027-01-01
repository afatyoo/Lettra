import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { demoBackend, type AccountInfo, type Backend, type Email } from "../data/backend";
import { Mailbox } from "./Mailbox";

async function buka() {
  render(<Mailbox backend={demoBackend()} onAccount={() => {}} />);
  await screen.findByText("Penawaran proyek migrasi email");
}

describe("Mailbox, pintasan keyboard", () => {
  it("? membuka bantuan pintasan dan Esc menutupnya", async () => {
    await buka();
    fireEvent.keyDown(document.body, { key: "?" });
    expect(await screen.findByRole("dialog", { name: "Pintasan keyboard" })).toBeTruthy();
    fireEvent.keyDown(document.body, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Pintasan keyboard" })).toBeNull());
  });

  it("j membuka email berikutnya setelah bantuan ditutup", async () => {
    await buka();
    fireEvent.keyDown(document.body, { key: "?" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Pintasan keyboard" })).toBeNull());
    fireEvent.keyDown(document.body, { key: "j" });
    await waitFor(() => expect(document.querySelector(".card.selected")).not.toBeNull());
  });

  it("compose-new dari tray membuka jendela tulis", async () => {
    const backend = demoBackend();
    const tangkap: { onNew?: () => void } = {};
    const asli = backend.subscribeDesktop;
    backend.subscribeDesktop = (h) => {
      tangkap.onNew = h.onNew;
      return asli ? asli.call(backend, h) : () => {};
    };
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText("Penawaran proyek migrasi email");
    tangkap.onNew?.();
    expect(await screen.findByRole("dialog", { name: "Email baru" })).toBeTruthy();
  });

  it("notifikasi membuka emailnya, dan berpindah akun dulu bila perlu", async () => {
    const backend = demoBackend();
    type Buka = NonNullable<Backend["subscribeDesktop"]> extends (h: infer H) => unknown ? H : never;
    let h: Buka | undefined;
    backend.subscribeDesktop = (x) => { h = x; return () => {}; };
    const pindah = vi.fn(async (email: string) => ({ email }) as AccountInfo);
    backend.switchAccount = pindah;
    const onAccount = vi.fn();
    const { unmount } = render(<Mailbox backend={backend} onAccount={onAccount} />);
    await screen.findByText("Penawaran proyek migrasi email");
    const email = (await backend.searchAdvanced({ text: "penawaran" }))[0];
    const target = { id: email.id, mailboxId: email.mailboxIds[0] };

    h!.onOpenEmail({ account: "lain@contoh.id", ...target });
    await waitFor(() => expect(onAccount).toHaveBeenCalledWith({ email: "lain@contoh.id" }));
    expect(document.querySelector(".card.selected")).toBeNull();
    unmount();

    const lain = demoBackend();
    Object.defineProperty(lain, "account", { value: "lain@contoh.id" });
    render(<Mailbox backend={lain} onAccount={() => {}} />);
    await waitFor(() => expect(document.querySelector(".card.selected")?.textContent).toContain("Penawaran proyek migrasi email"));
  });

  it("pengingat tugas akun lain berpindah akun lalu membuka tugasnya, tanpa mengganggu jendela tulis", async () => {
    type Buka = Parameters<NonNullable<Backend["subscribeDesktop"]>>[0];
    let h: Buka | undefined;
    const backend = demoBackend();
    backend.subscribeDesktop = (x) => { h = x; return () => {}; };
    backend.switchAccount = vi.fn(async (email: string) => ({ email }) as AccountInfo);
    const onAccount = vi.fn();
    const { unmount } = render(<Mailbox backend={backend} onAccount={onAccount} />);
    await screen.findByText("Penawaran proyek migrasi email");
    const lain = demoBackend();
    Object.defineProperty(lain, "account", { value: "lain@contoh.id" });
    const tugas = (await lain.tasks()).find((x) => !x.parent)!;

    h!.onNew();
    await screen.findByRole("dialog", { name: "Email baru" });
    h!.onOpenTask!({ account: "lain@contoh.id", uid: tugas.uid });
    expect(backend.switchAccount).not.toHaveBeenCalled();
    unmount();

    const { unmount: tutup } = render(<Mailbox backend={backend} onAccount={onAccount} />);
    await screen.findByText("Penawaran proyek migrasi email");
    h!.onOpenTask!({ account: "lain@contoh.id", uid: tugas.uid });
    await waitFor(() => expect(onAccount).toHaveBeenCalledWith({ email: "lain@contoh.id" }));
    tutup();

    render(<Mailbox backend={lain} onAccount={() => {}} />);
    expect((await screen.findByLabelText<HTMLInputElement>("Judul")).value).toBe(tugas.title);
  });

  it("mailto dari OS mengisi alamat, subjek, dan isi", async () => {
    const backend = demoBackend();
    const tangkap: { onMailto?: (d: { to: string; cc: string; bcc: string; subject: string; body: string }) => void } = {};
    const asli = backend.subscribeDesktop;
    backend.subscribeDesktop = (h) => {
      tangkap.onMailto = h.onMailto;
      return asli ? asli.call(backend, h) : () => {};
    };
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText("Penawaran proyek migrasi email");
    await backend.setSetting("signature", "Salam, Uji");
    tangkap.onMailto?.({ to: "a@b.test", cc: "", bcc: "", subject: "Halo", body: "baris satu\nbaris dua" });
    const dialog = await screen.findByRole("dialog", { name: "Email baru" });
    await waitFor(() => expect(dialog.querySelector(".editor")?.innerHTML).toContain("baris satu<br>baris dua"));
    // Tanda tangan ada di bawah isi dari tautannya.
    expect(dialog.querySelector(".editor")?.textContent).toMatch(/baris dua.*Salam, Uji$/);
    expect(screen.getByRole("button", { name: "Hapus a@b.test" })).toBeTruthy();
  });
});

describe("Mailbox, pencarian akun IMAP", () => {
  async function cari(searchServer: () => Promise<Email[] | null>) {
    const backend = demoBackend();
    const caps = await backend.capabilities();
    backend.capabilities = async () => ({ ...caps, calendarInvites: false });
    backend.searchServer = vi.fn(searchServer);
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText("Penawaran proyek migrasi email");
    const contoh = (await backend.searchAdvanced({ text: "penawaran" }))[0];
    fireEvent.change(document.querySelector("#search")!, { target: { value: "penawaran" } });
    return { backend, contoh };
  }

  it("menambahkan email lama dari server tanpa menggandakan yang sudah tampil", async () => {
    let jawab: (list: Email[]) => void = () => {};
    const { contoh, backend } = await cari(() => new Promise((ok) => { jawab = ok; }));
    await screen.findByText("Mencari juga di server…");
    await waitFor(() => expect(backend.searchServer).toHaveBeenCalledTimes(1));
    jawab([contoh, { ...contoh, id: "lama", threadId: "lama", subject: "Arsip tahun 2020", receivedAt: "2020-01-01T00:00:00Z" }]);
    await screen.findByText("Arsip tahun 2020");
    expect(screen.queryByText("Mencari juga di server…")).toBeNull();
    expect(document.querySelectorAll(".list-scroll .card")).toHaveLength(2);
    // Di luar kolom daftar, baris ini menjadi sel grid baru dan menggeser seluruh tata letak.
    expect(screen.getByRole("button", { name: "Simpan pencarian" }).closest(".list")).toBeTruthy();
  });

  it("server gagal: hasil dari komputer ini tetap tampil dengan penjelasan", async () => {
    await cari(async () => { throw "Tidak tersambung"; });
    await screen.findByText(/Pencarian di server gagal/);
    expect(within(screen.getByLabelText("Daftar email")).getByText("Penawaran proyek migrasi email")).toBeTruthy();
    expect(screen.queryByText("Mencari juga di server…")).toBeNull();
  });
});

describe("Mailbox, pencarian akun Exchange, JMAP, dan POP3", () => {
  it.each([["ews://mail.contoh.test:443", true], ["https://mail.contoh.test", false], ["pop://mail.contoh.test:995", false]])("%s: keterangan pencarian server tampil: %s", async (server, tampil) => {
    const backend = { ...demoBackend(), server };
    backend.searchServer = vi.fn(() => new Promise<Email[] | null>(() => {}));
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText("Penawaran proyek migrasi email");
    fireEvent.change(document.querySelector("#search")!, { target: { value: "penawaran" } });
    await waitFor(() => expect(backend.searchServer).toHaveBeenCalledTimes(1));
    expect(screen.queryByText("Mencari juga di server…") !== null).toBe(tampil);
  });
});

describe("Mailbox, subfolder folder sistem", () => {
  it("menaruh Inbox/Billing di bawah Inbox, bukan di daftar Folder", async () => {
    const backend = demoBackend();
    const asli = backend.snapshot.bind(backend);
    backend.snapshot = async (...args: Parameters<typeof asli>) => {
      const s = await asli(...args);
      const inbox = s.folders.find((f) => f.role === "inbox")!;
      return { ...s, folders: [...s.folders, { id: "bill", name: "TagihanX", role: null, unread: 0, total: 0, depth: 1, path: `${inbox.path || inbox.name}/TagihanX` }, { id: "imp", name: "Impor backup", role: null, unread: 0, total: 0 }] };
    };
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    const billing = (await screen.findAllByText("TagihanX"))[0];
    const rows = [...document.querySelectorAll(".side .nav-item")].map((b) => b.textContent ?? "");
    const iInbox = rows.findIndex((r) => r.trim().startsWith("Kotak Masuk"));
    const iBill = rows.findIndex((r) => r.includes("TagihanX"));
    const iImpor = rows.findIndex((r) => r.includes("Impor backup"));
    expect(billing).toBeTruthy();
    expect(iBill).toBe(iInbox + 1);
    expect(iImpor).toBeGreaterThan(iBill);
  });
});

describe("Mailbox, ubah dan hapus label", () => {
  async function bukaLabel() {
    const backend = demoBackend();
    const contoh = (await backend.searchAdvanced({ text: "penawaran" }))[0];
    await backend.labelApply([contoh.id], "proyek", true);
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await waitFor(() => expect(document.querySelector(".pill")?.textContent).toBe("Proyek"));
    return backend;
  }
  async function bukaFormulir() {
    fireEvent.click(await screen.findByRole("button", { name: "Menu label Proyek" }));
    fireEvent.click(screen.getByText("Ubah nama dan warna"));
    return screen.getByLabelText("Nama label") as HTMLInputElement;
  }

  it("nama dan warna baru langsung tampil di sidebar, daftar email, judul, dan filter", async () => {
    const backend = await bukaLabel();
    const rename = vi.spyOn(backend, "labelRename");
    fireEvent.click(document.querySelector(".label-row .nav-item")!);
    await waitFor(() => expect(document.querySelector(".label-row .active")).not.toBeNull());
    const input = await bukaFormulir();
    expect(document.activeElement).toBe(input);
    fireEvent.change(input, { target: { value: "Klien A" } });
    fireEvent.click(screen.getByRole("button", { name: "Warna #2f9e6e" }));
    fireEvent.keyDown(input, { key: "Enter" });
    const menu = await screen.findByRole("button", { name: "Menu label Klien A" });
    expect(document.activeElement).toBe(menu);
    expect(rename).toHaveBeenCalledWith("proyek", "Klien A", "#2f9e6e");
    expect(document.querySelector(".label-row .nav-item")?.textContent?.trim()).toBe("Klien A");
    expect(screen.getByRole("heading", { name: "Klien A" })).toBeTruthy();
    fireEvent.click(screen.getByTitle("Kotak Masuk"));
    await waitFor(() => expect(document.querySelector(".pill")?.textContent).toBe("Klien A"));
    expect((document.querySelector(".pill") as HTMLElement).style.background).toBe("rgb(47, 158, 110)");
    fireEvent.change(document.querySelector("#search")!, { target: { value: "label:proyek" } });
    expect(await screen.findByText("Label Klien A")).toBeTruthy();
  });

  it("nama kosong atau sudah dipakai: pesan tampil dan ketikan tetap ada, Escape membatalkan", async () => {
    await bukaLabel();
    const input = await bukaFormulir();
    fireEvent.change(input, { target: { value: " " } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.getByRole("alert").textContent).toBe("Nama label harus diisi");
    fireEvent.change(input, { target: { value: "penting" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Label ini sudah ada"));
    expect(input.value).toBe("penting");
    fireEvent.keyDown(input, { key: "Escape" });
    expect(screen.queryByLabelText("Nama label")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Menu label Proyek" }));
  });

  it("hapus label minta konfirmasi, dan kegagalan tampil di barisnya", async () => {
    const backend = await bukaLabel();
    const hapus = vi.spyOn(backend, "labelDelete").mockRejectedValueOnce("Tidak tersambung");
    fireEvent.click(screen.getByRole("button", { name: "Menu label Proyek" }));
    fireEvent.click(screen.getByText("Hapus", { selector: ".label-row .link" }));
    expect(hapus).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Tidak tersambung"));
    fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Menu label Proyek" })).toBeNull());
  });

  it("menghapus label yang sedang dibuka kembali ke Kotak Masuk", async () => {
    await bukaLabel();
    fireEvent.click(document.querySelector(".label-row .nav-item")!);
    fireEvent.click(screen.getByRole("button", { name: "Menu label Proyek" }));
    fireEvent.click(screen.getByText("Hapus", { selector: ".label-row .link" }));
    fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));
    await waitFor(() => expect(screen.getByTitle("Kotak Masuk").className).toContain("active"));
  });
});

describe("Mailbox, jendela sempit", () => {
  const lebar = (n: number) => { window.innerWidth = n; fireEvent(window, new Event("resize")); };
  afterEach(() => { window.innerWidth = 1280; });

  it("sidebar menciut sendiri, bisa dilebarkan, dan kembali saat jendela lebar", async () => {
    await buka();
    expect(screen.getByRole("button", { name: "Ciutkan sidebar" })).toBeTruthy();
    lebar(900);
    fireEvent.click(await screen.findByRole("button", { name: "Lebarkan sidebar" }));
    expect(await screen.findByRole("button", { name: "Ciutkan sidebar" })).toBeTruthy();
    lebar(1280);
    await waitFor(() => expect(document.querySelector(".app.collapsed")).toBeNull());
  });
});

describe("Mailbox, balas dan teruskan", () => {
  const bagian = async (over: Partial<Email>) => {
    const backend = demoBackend();
    const asli = backend.snapshot;
    backend.snapshot = async (...a) => { const s = await asli.apply(backend, a); return { ...s, emails: s.emails.map((m, i) => (i === 0 ? { ...m, ...over } : m)) }; };
    return backend;
  };
  const isi = async () => {
    const box = await screen.findByRole("dialog", { name: "Email baru" });
    return [...box.querySelectorAll(".rcpt-name")].map((x) => x.textContent);
  };

  it("teruskan sebelum isi email termuat tetap membawa lampirannya", async () => {
    const backend = demoBackend();
    const buka = backend.open.bind(backend);
    let lepas = () => {};
    const tahan = new Promise<void>((ok) => { lepas = ok; });
    backend.open = async (...a) => { await tahan; return { ...(await buka(...a)), attachments: [{ name: "penawaran.pdf", mime: "application/pdf", size: 10, blobId: "b1" }] } as Awaited<ReturnType<Backend["open"]>>; };
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    fireEvent.click(await screen.findByText("Penawaran proyek migrasi email"));
    fireEvent.keyDown(document.body, { key: "f" });
    lepas();
    const box = await screen.findByRole("dialog", { name: "Email baru" });
    expect(within(box).getByText(/penawaran\.pdf/)).toBeTruthy();
  });

  it("balas semua: alamat mirip milik orang lain tetap ikut, dan tidak ada yang dobel", async () => {
    const me = demoBackend().account;
    const backend = await bagian({ fromEmail: "budi@contoh.test", replyTo: "", to: `Uji <${me}>, Abu <abu${me}>, Budi <budi@contoh.test>`, cc: "sari@contoh.test, Sari <SARI@contoh.test>" });
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    fireEvent.click(await screen.findByText("Penawaran proyek migrasi email"));
    fireEvent.keyDown(document.body, { key: "a" });
    expect(await isi()).toEqual(["budi@contoh.test", "Abu", "sari@contoh.test"]);
  });

  it("balasan dikirim dari alamat yang menerima emailnya", async () => {
    const backend = await bagian({ fromEmail: "budi@contoh.test", replyTo: "", to: "Tim IT <IT@lettra.test>, Sari <sari@contoh.test>", cc: "" });
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    fireEvent.click(await screen.findByText("Penawaran proyek migrasi email"));
    fireEvent.keyDown(document.body, { key: "a" });
    expect(await isi()).toEqual(["budi@contoh.test", "Sari"]);
    await waitFor(() => expect((screen.getByLabelText("Dari") as HTMLSelectElement).value).toBe("id2"));
  });
});

describe("Mailbox, membuka email", () => {
  const M1 = "Penawaran proyek migrasi email";
  const M2 = "Jadwal rapat mingguan";
  const baris = (id: string) => document.querySelector(`[data-mail="${id}"]`)!;
  type Desktop = Parameters<Backend["subscribeDesktop"]>[0];
  const siap = async (backend: Backend) => {
    const tangkap: { h?: Desktop } = {};
    backend.subscribeDesktop = (x) => { tangkap.h = x; return () => {}; };
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText(M1);
    return () => tangkap.h!;
  };

  it("klik lagi email yang sudah terbuka tidak membuang isinya", async () => {
    const backend = demoBackend();
    await siap(backend);
    fireEvent.click(baris("m1"));
    await screen.findByRole("button", { name: "Pratinjau penawaran.pdf" });
    fireEvent.click(document.querySelector(".card.selected")!);
    // Isinya sudah ada, jadi meneruskan tidak perlu memuat ulang walau koneksi putus.
    backend.open = async () => { throw "offline"; };
    fireEvent.keyDown(document.body, { key: "f" });
    const box = await screen.findByRole("dialog", { name: "Email baru" });
    expect(within(box).getByText(/penawaran\.pdf/)).toBeTruthy();
  });

  it("notifikasi saat mencari tetap membuka emailnya dan menandainya dibaca", async () => {
    const backend = demoBackend();
    const h = await siap(backend);
    fireEvent.change(document.querySelector("#search")!, { target: { value: "Maintenance" } });
    await waitFor(() => expect(document.querySelectorAll(".card")).toHaveLength(1));
    act(() => h().onOpenEmail({ account: backend.account, id: "m1", mailboxId: "inbox" }));
    await waitFor(() => expect(document.querySelector(".reader .subject")?.textContent).toBe(M1));
    await waitFor(async () => expect((await backend.snapshot({ mailbox: "inbox" })).emails.find((m) => m.id === "m1")?.unread).toBe(false));
  });

  it("notifikasi untuk folder lain menandai emailnya dibaca", async () => {
    const backend = demoBackend();
    await backend.actionBulk("move", ["m2"], undefined, "archive");
    await backend.actionBulk("seen", ["m2"], false);
    const h = await siap(backend);
    act(() => h().onOpenEmail({ account: backend.account, id: "m2", mailboxId: "archive" }));
    await waitFor(() => expect(document.querySelector(".reader .subject")?.textContent).toBe(M2));
    await waitFor(async () => expect((await backend.snapshot({ mailbox: "archive" })).emails.find((m) => m.id === "m2")?.unread).toBe(false));
  });

  it("percakapan email sebelumnya tidak ikut tampil kalau yang baru gagal dimuat", async () => {
    const backend = demoBackend();
    const asli = backend.thread.bind(backend);
    backend.thread = async (id) => {
      if (id !== M1) throw "offline";
      const list = await asli(id);
      return [...list, { ...list[0], id: "balasan", preview: "Isi percakapan lama" }];
    };
    await siap(backend);
    fireEvent.click(baris("m1"));
    await screen.findByText("Isi percakapan lama");
    fireEvent.click(baris("m2"));
    expect(screen.queryByText("Isi percakapan lama")).toBeNull();
  });

  it("tulis dari baki memakai tanda tangan yang baru termuat", async () => {
    const backend = demoBackend();
    let lepas = () => {};
    const tahan = new Promise<void>((ok) => { lepas = ok; });
    backend.settings = async () => { await tahan; return { signature: "Salam uji" }; };
    const h = await siap(backend);
    await act(async () => { lepas(); await new Promise((r) => setTimeout(r, 20)); });
    act(() => h().onNew());
    const box = await screen.findByRole("dialog", { name: "Email baru" });
    await waitFor(() => expect(box.querySelector(".editor")?.textContent).toContain("Salam uji"));
  });

  it("tautan mencurigakan di isi email ditanyakan dulu", async () => {
    const backend = demoBackend();
    const asli = backend.open.bind(backend);
    backend.open = async (...a) => ({ ...(await asli(...a)), html: "<a href='http://a.test/x'>x</a>" });
    const buka = vi.fn(async () => {});
    backend.openLink = buka;
    await siap(backend);
    fireEvent.click(baris("m1"));
    const frame = await screen.findByTitle<HTMLIFrameElement>("Isi email");
    // Isi emailnya bisa terpasang sedikit setelah bingkainya muncul.
    const dialog = await waitFor(() => {
      act(() => { window.dispatchEvent(new MessageEvent("message", { data: { lettra: "link", href: "http://a.test/x" }, source: frame.contentWindow })); });
      return screen.getByRole("alertdialog");
    });
    const tanya = within(dialog);
    expect(tanya.getByText("http://a.test/x")).toBeTruthy();
    expect(buka).not.toHaveBeenCalled();
    fireEvent.click(tanya.getByRole("button", { name: "Ya, buka" }));
    expect(buka).toHaveBeenCalledWith("http://a.test/x");
    act(() => { window.dispatchEvent(new MessageEvent("message", { data: { lettra: "link", href: "https://jahat.test/x", text: "www.bank.test" }, source: frame.contentWindow })); });
    expect(within(screen.getByRole("alertdialog")).getByText("https://jahat.test/x")).toBeTruthy();
    expect(buka).toHaveBeenCalledTimes(1);
  });
});

describe("Mailbox, muat email lama", () => {
  it("tidak bilang habis kalau masih ada email di cache yang baru ditampilkan", async () => {
    const backend = demoBackend();
    backend.live = true;
    backend.loadOlder = vi.fn(async () => 0);
    const asli = backend.snapshot.bind(backend);
    let isi = 500;
    backend.snapshot = async (v, limit = 500) => {
      const s = await asli(v, limit);
      return { ...s, emails: Array.from({ length: Math.min(isi, limit) }, (_, i) => ({ ...s.emails[0], id: `x${i}`, threadId: `x${i}` })) };
    };
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    // 520 baris butuh beberapa detik di komputer yang lambat.
    const tombol = await screen.findByRole("button", { name: "Muat email lama" }, { timeout: 15_000 });
    isi = 520;
    fireEvent.click(tombol);
    await waitFor(() => expect(document.querySelectorAll(".card").length).toBe(520), { timeout: 15_000 });
    expect(screen.queryByText("Tidak ada email yang lebih lama.")).toBeNull();
    fireEvent.click(tombol);
    expect(await screen.findByText("Tidak ada email yang lebih lama.", {}, { timeout: 15_000 })).toBeTruthy();
  }, 40_000);
});

describe("Mailbox, percakapan, label, dan urungkan", () => {
  const M1 = "Penawaran proyek migrasi email";
  const siap = async (backend: Backend) => {
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText(M1);
  };
  const baris = (id: string) => document.querySelector(`[data-mail="${id}"]`)!;

  it("Buka email ini untuk balasan di folder lain tidak mengosongkan panel baca", async () => {
    const backend = demoBackend();
    const asli = backend.thread.bind(backend);
    backend.thread = async (id) => {
      const list = await asli(id);
      return id === M1 ? [...list, { ...list[0], id: "terkirim", mailboxIds: ["sent"], fromName: "Uji", preview: "Balasan saya", subject: `Re: ${M1}` }] : list;
    };
    const open = backend.open.bind(backend);
    backend.open = async (id, r) => open(id === "terkirim" ? "m1" : id, r);
    await siap(backend);
    fireEvent.click(baris("m1"));
    fireEvent.click(await screen.findByText("Balasan saya"));
    fireEvent.click(await screen.findByRole("button", { name: /^Buka email ini/ }));
    await waitFor(() => expect(document.querySelector(".reader .subject")?.textContent).toBe(`Re: ${M1}`));
  });

  it("j melanjutkan dari barisnya walau yang terbuka bukan email terbaru percakapan", async () => {
    const backend = demoBackend();
    const asli = backend.snapshot.bind(backend);
    let ids: string[] = [];
    backend.snapshot = async (v, l) => {
      const s = await asli(v, l);
      const [a, b, ...rest] = s.emails;
      ids = [a.id, b.id, rest[0].id];
      return { ...s, emails: [a, b, { ...b, id: "lama", preview: "Email lama percakapan", receivedAt: "2020-01-01T00:00:00Z" }, ...rest] };
    };
    const thread = backend.thread.bind(backend);
    backend.thread = async (id) => { const l = await thread(id); return l[0]?.id === ids[1] ? [...l, { ...l[0], id: "lama", preview: "Email lama percakapan", receivedAt: "2020-01-01T00:00:00Z" }] : l; };
    const open = backend.open.bind(backend);
    backend.open = async (id, r) => open(id === "lama" ? ids[1] : id, r);
    await siap(backend);
    fireEvent.click(baris(ids[1]));
    fireEvent.click(await screen.findByText("Email lama percakapan"));
    fireEvent.click(await screen.findByRole("button", { name: /^Buka email ini/ }));
    fireEvent.keyDown(document.body, { key: "j" });
    await waitFor(() => expect(document.querySelector(".card.selected")?.getAttribute("data-mail")).toBe(ids[2]));
  });

  it("j di filter belum dibaca lanjut ke baris berikutnya, bukan kembali ke atas", async () => {
    const backend = demoBackend();
    const list = (await backend.snapshot({ mailbox: "inbox" })).emails.map((m) => m.id);
    await backend.actionBulk("seen", list, false);
    await siap(backend);
    fireEvent.change(screen.getByRole("combobox", { name: "Filter" }), { target: { value: "unread" } });
    fireEvent.click(baris(list[1]));
    await waitFor(() => expect(baris(list[1])).toBeNull());
    fireEvent.keyDown(document.body, { key: "j" });
    await waitFor(() => expect(document.querySelector(".reader .subject")).not.toBeNull());
    await waitFor(async () => {
      const now = (await backend.snapshot({ mailbox: "inbox" })).emails;
      expect(now.find((m) => m.id === list[2])!.unread).toBe(false);
      expect(now.find((m) => m.id === list[0])!.unread).toBe(true);
    });
  });

  it("label yang dipasang dari hasil pencarian langsung terlihat", async () => {
    const backend = demoBackend();
    await siap(backend);
    fireEvent.change(document.querySelector("#search")!, { target: { value: "penawaran" } });
    await waitFor(() => expect(document.querySelectorAll(".card")).toHaveLength(1));
    fireEvent.click(document.querySelector(".card")!);
    fireEvent.click(within(document.querySelector(".tools") as HTMLElement).getByRole("button", { name: "Label" }));
    const kotak = within(await screen.findByRole("dialog", { name: "Label" })).getByLabelText("Penting") as HTMLInputElement;
    fireEvent.click(kotak);
    await waitFor(() => expect(kotak.checked).toBe(true));
    expect(document.querySelector(".card .pill")?.textContent).toBe("Penting");
  });

  it("Urungkan hanya sekali: pemberitahuannya langsung hilang", async () => {
    const backend = demoBackend();
    await siap(backend);
    fireEvent.click(baris("m1"));
    fireEvent.keyDown(document.body, { key: "e" });
    fireEvent.click(await screen.findByRole("button", { name: "Urungkan" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Urungkan" })).toBeNull());
    await waitFor(() => expect(baris("m1")).not.toBeNull());
  });

  it("dua arsip berturut-turut: Urungkan yang kedua mendapat waktu penuh", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      await siap(demoBackend());
      for (const id of ["m1", "m2"]) {
        fireEvent.click(within(baris(id) as HTMLElement).getByRole("button", { name: "Arsipkan" }));
        await waitFor(() => expect(baris(id)).toBeNull());
        act(() => { vi.advanceTimersByTime(4000); });
      }
      expect(screen.getByRole("button", { name: "Urungkan" })).toBeTruthy();
      act(() => { vi.advanceTimersByTime(3000); });
      expect(screen.queryByRole("button", { name: "Urungkan" })).toBeNull();
    } finally { vi.useRealTimers(); }
  });

  it("jawaban daftar yang datang terlambat tidak menimpa yang lebih baru", async () => {
    const backend = demoBackend();
    await siap(backend);
    const asli = backend.snapshot.bind(backend);
    let lepas = () => {};
    let n = 0;
    backend.snapshot = async (v, l) => {
      const s = await asli(v, l);
      n += 1;
      if (n === 1) await new Promise<void>((ok) => { lepas = ok; });
      return s;
    };
    await act(async () => { await backend.action("flag", "m2", true); });
    await act(async () => { await backend.actionBulk("move", ["m1"], undefined, "archive"); });
    await waitFor(() => expect(baris("m1")).toBeNull());
    await act(async () => { lepas(); await new Promise((r) => setTimeout(r, 10)); });
    expect(baris("m1")).toBeNull();
  });

  it("notifikasi yang emailnya tidak ketemu tidak membuka email itu belakangan", async () => {
    const backend = demoBackend();
    type Desktop = Parameters<Backend["subscribeDesktop"]>[0];
    let h!: Desktop;
    backend.subscribeDesktop = (x) => { h = x; return () => {}; };
    await backend.actionBulk("move", ["m1"], undefined, "archive");
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await waitFor(() => expect(baris("m2")).not.toBeNull());
    act(() => h.onOpenEmail({ account: backend.account, id: "m1", mailboxId: "junk" }));
    await waitFor(() => expect(baris("m2")).toBeNull());
    fireEvent.click(document.querySelector('.nav-item[title="Arsip"]')!);
    await waitFor(() => expect(baris("m1")).not.toBeNull());
    await act(async () => {});
    expect(document.querySelector(".card.selected")).toBeNull();
  });

  it("password akun Exchange yang ditolak bisa diganti tanpa mengeluarkan akun", async () => {
    const backend = demoBackend();
    Object.defineProperty(backend, "server", { value: "ews://mail.contoh.test:443" });
    backend.mailPassword = vi.fn(async () => {});
    const asli = backend.subscribe.bind(backend);
    backend.subscribe = (a, onStatus) => { onStatus({ offline: false, needLogin: true, message: "ditolak" }); return asli(a, onStatus); };
    await siap(backend);
    expect(await screen.findByText("Password ditolak server. Masukkan password baru:")).toBeTruthy();
  });

  it("pencarian lanjutan menamai folder sistem seperti di sidebar", async () => {
    const backend = demoBackend();
    const asli = backend.snapshot.bind(backend);
    backend.snapshot = async (v, l) => { const s = await asli(v, l); return { ...s, folders: s.folders.map((f) => (f.role === "sent" ? { ...f, name: "Sent Items" } : f)) }; };
    await siap(backend);
    fireEvent.click(screen.getByRole("button", { name: "Filter" }));
    const pilihan = within(await screen.findByLabelText("Folder")).getAllByRole("option").map((o) => o.textContent);
    expect(pilihan).toContain("Terkirim");
    expect(pilihan).not.toContain("Sent Items");
  });

  it("Label baru di sidebar tanpa email terbuka: labelnya tidak bisa dicentang", async () => {
    await siap(demoBackend());
    fireEvent.click(screen.getByRole("button", { name: "Label baru" }));
    const menu = within(await screen.findByRole("dialog", { name: "Label" }));
    expect((menu.getByLabelText("Penting") as HTMLInputElement).disabled).toBe(true);
  });
});
