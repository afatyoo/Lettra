import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { demoBackend, type Backend } from "../data/backend";
import { setLang } from "../i18n";
import { Mailbox } from "./Mailbox";

const PENAWARAN = "Penawaran proyek migrasi email";
const PIKET = "Jadwal piket kantor";
const WORK = "kerja@contoh.test";

beforeEach(() => localStorage.clear());
afterEach(() => { setLang("id"); document.documentElement.removeAttribute("data-theme"); });

async function buka(backend: Backend = demoBackend(), onAccount = vi.fn()) {
  render(<Mailbox backend={backend} onAccount={onAccount} />);
  await screen.findByText(PENAWARAN);
  await screen.findByRole("button", { name: "Kalender" });
  return { backend, onAccount };
}
const tekan = (key: string, init: object = {}) => fireEvent.keyDown(document.activeElement ?? document.body, { key, ...init });
const pintas = (el: Element = document.activeElement ?? document.body) => fireEvent.keyDown(el, { key: "P", metaKey: true, shiftKey: true });
const palet = () => screen.queryByRole("dialog", { name: "Palet perintah" });
const kolom = () => screen.getByRole("combobox", { name: "Cari perintah" });
const ketik = (value: string) => fireEvent.change(kolom(), { target: { value } });
const isi = () => within(palet()!).getAllByRole("option").map((o) => o.querySelector(".palette-label")!.textContent);
const aktif = () => document.getElementById(kolom().getAttribute("aria-activedescendant")!)!.querySelector(".palette-label")!.textContent;
const card = (text: string) => screen.getAllByText(text).map((x) => x.closest<HTMLElement>(".card")).find(Boolean)!;
function jalankan(teks: string) {
  pintas();
  ketik(teks);
  expect(aktif()).toBe(teks);
  tekan("Enter");
  expect(palet()).toBeNull();
}
const di = async (b: Backend, mailbox: string) => (await b.snapshot({ mailbox })).emails.map((m) => m.subject);

describe("membuka dan menutup palet", () => {
  it("terbuka dengan Cmd atau Ctrl+Shift+P, juga saat mengetik, dan fokus kembali setelah Esc", async () => {
    await buka();
    const cari = document.querySelector<HTMLInputElement>("#search")!;
    cari.focus();
    expect(fireEvent.keyDown(cari, { key: "p", ctrlKey: true, shiftKey: true })).toBe(false);
    expect(document.activeElement).toBe(kolom());
    tekan("Escape");
    expect(palet()).toBeNull();
    expect(document.activeElement).toBe(cari);
  });

  it("terbuka juga saat fokus ada di dalam isi email", async () => {
    await buka();
    fireEvent.click(card(PENAWARAN));
    const frame = await waitFor(() => { const f = document.querySelector<HTMLIFrameElement>("iframe.mail-body"); expect(f).toBeTruthy(); return f!; });
    fireEvent(window, new MessageEvent("message", { data: { lettra: "palette" }, source: window }));
    expect(palet()).toBeNull();
    fireEvent(window, new MessageEvent("message", { data: { lettra: "palette" }, source: frame.contentWindow }));
    expect(document.activeElement).toBe(kolom());
  });

  it("Cmd+P dan Cmd+K tidak membuka palet", async () => {
    await buka();
    fireEvent.keyDown(document.body, { key: "p", metaKey: true });
    fireEvent.keyDown(document.body, { key: "k", metaKey: true });
    expect(palet()).toBeNull();
    expect(document.activeElement?.id).toBe("search");
  });

  it("fokus tidak keluar dari palet dan pintasan di belakangnya tidak jalan", async () => {
    await buka();
    fireEvent.click(card(PENAWARAN));
    pintas();
    expect(tekan("Tab")).toBe(false);
    expect(document.activeElement).toBe(kolom());
    tekan("n", { metaKey: true });
    expect(screen.queryByRole("dialog", { name: "Email baru" })).toBeNull();
  });

  it("tidak menutupi dialog lain yang bisa berisi isian", async () => {
    await buka();
    fireEvent.click(screen.getByRole("button", { name: "Pengaturan" }));
    await screen.findByRole("dialog", { name: "Pengaturan" });
    pintas();
    expect(palet()).toBeNull();
  });

  it("menggantikan bantuan pintasan, yang juga menyebut palet", async () => {
    await buka();
    fireEvent.keyDown(document.body, { key: "?" });
    expect(within(screen.getByRole("dialog", { name: "Pintasan keyboard" })).getByText("Palet perintah")).toBeTruthy();
    pintas();
    expect(palet()).toBeTruthy();
    expect(screen.queryByRole("dialog", { name: "Pintasan keyboard" })).toBeNull();
  });
});

describe("memakai palet dengan keyboard", () => {
  it("panah, Home, dan End memindahkan pilihan dan berputar di ujung", async () => {
    await buka();
    pintas();
    const semua = isi();
    expect(aktif()).toBe(semua[0]);
    tekan("ArrowDown");
    expect(aktif()).toBe(semua[1]);
    tekan("End");
    expect(aktif()).toBe(semua[semua.length - 1]);
    tekan("ArrowDown");
    expect(aktif()).toBe(semua[0]);
    tekan("ArrowUp");
    expect(aktif()).toBe(semua[semua.length - 1]);
    tekan("Home");
    expect(aktif()).toBe(semua[0]);
    expect(within(palet()!).getAllByRole("option", { selected: true })).toHaveLength(1);
    expect(within(palet()!).getByRole("status").textContent).toBe(`${semua.length} perintah`);
  });

  it("Enter saat menyusun huruf (IME) tidak menjalankan perintah", async () => {
    await buka();
    pintas();
    fireEvent.keyDown(kolom(), { key: "Enter", isComposing: true });
    expect(palet()).toBeTruthy();
  });

  it("membuka folder, layar, dan bagian Pengaturan", async () => {
    await buka();
    jalankan("Terkirim");
    await waitFor(() => expect(document.querySelector(".list-head h2")?.textContent).toBe("Terkirim"));
    jalankan("Tugas");
    expect(screen.getByRole("button", { name: "Tugas" }).getAttribute("aria-current")).toBe("page");
    jalankan("Tanda tangan");
    expect((await screen.findByRole("tab", { name: "Tanda tangan" })).getAttribute("aria-selected")).toBe("true");
  });

  it("mencari teks yang diketik di email", async () => {
    await buka();
    pintas();
    ketik("piket zzz");
    expect(isi()).toEqual(["Cari \"piket zzz\" di email"]);
    tekan("Enter");
    expect(document.querySelector<HTMLInputElement>("#search")!.value).toBe("piket zzz");
    expect(localStorage.getItem("lettra.palette")).toBeNull();
  });

  it("yang terakhir dipakai muncul paling atas, dan tema tersimpan", async () => {
    const { backend } = await buka();
    jalankan("Tema gelap");
    await waitFor(() => expect(document.documentElement.getAttribute("data-theme")).toBe("dark"));
    expect((await backend.settings()).theme).toBe("dark");
    pintas();
    expect(isi()[0]).toBe("Tema gelap");
  });

  it("ganti akun memakai jalur yang sama dengan pemilih akun", async () => {
    const { onAccount } = await buka();
    jalankan(`Ganti ke akun ${WORK}`);
    await waitFor(() => expect(onAccount).toHaveBeenCalledWith(expect.objectContaining({ email: WORK })));
  });

  it("mencocokkan nama dalam bahasa yang dipakai", async () => {
    await buka();
    setLang("en");
    pintas();
    fireEvent.change(screen.getByRole("combobox", { name: "Search commands" }), { target: { value: "dark" } });
    expect(within(screen.getByRole("dialog", { name: "Command palette" })).getByRole("option", { selected: true }).textContent).toBe("Dark theme");
  });
});

describe("perintah yang ditampilkan", () => {
  it("tindakan email hanya ada bila ada email yang terbuka, dan hanya di layar email", async () => {
    await buka();
    pintas();
    expect(isi()).not.toContain("Balas");
    expect(isi()).not.toContain("Hapus");
    tekan("Escape");
    fireEvent.click(card(PENAWARAN));
    pintas();
    expect(isi()).toEqual(expect.arrayContaining(["Balas", "Balas semua", "Teruskan", "Arsipkan", "Hapus"]));
    expect(within(palet()!).getByText(`Email: ${PENAWARAN}`)).toBeTruthy();
    expect(within(palet()!).getByRole("option", { name: /^Arsipkan/ }).textContent).toBe("ArsipkanE");
    tekan("Escape");
    fireEvent.click(screen.getByRole("button", { name: "Catatan" }));
    pintas();
    expect(isi()).not.toContain("Hapus");
  });

  it("kalender, kontak, dan kotak masuk gabungan mengikuti akunnya", async () => {
    const backend = demoBackend();
    const caps = await backend.capabilities();
    backend.capabilities = async () => ({ ...caps, calendars: false, contacts: false, sieve: false });
    backend.accounts = async () => [{ email: backend.account, server: "", unread: 0, current: true }];
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText(PENAWARAN);
    pintas();
    const semua = isi();
    for (const x of ["Kalender", "Kontak", "Semua kotak masuk"]) expect(semua).not.toContain(x);
    expect(semua).toEqual(expect.arrayContaining(["Kotak Masuk", "Tugas", "Catatan", "Berbintang"]));
    ketik("aturan");
    expect(isi()).not.toContain("Aturan");
  });

  it("jendela tulis terbuka: teks dan email di belakangnya aman", async () => {
    await buka();
    fireEvent.click(card(PENAWARAN));
    fireEvent.keyDown(document.body, { key: "n", metaKey: true });
    const subjek = await screen.findByLabelText("Subjek");
    fireEvent.change(subjek, { target: { value: "Belum selesai" } });
    subjek.focus();
    pintas();
    for (const teks of ["", "balas", "hapus", "pindahkan", "email baru", "ganti ke akun"]) {
      ketik(teks);
      for (const x of ["Balas", "Hapus", "Arsipkan", "Email baru", "Pindahkan ke Sampah", `Ganti ke akun ${WORK}`]) expect(isi()).not.toContain(x);
    }
    ketik("Kalender");
    tekan("Enter");
    expect((screen.getByLabelText("Subjek") as HTMLInputElement).value).toBe("Belum selesai");
    expect(document.activeElement).toBe(screen.getByLabelText("Subjek"));
  });

  it("isi email: kursor kembali ke tempat semula", async () => {
    await buka();
    fireEvent.keyDown(document.body, { key: "n", metaKey: true });
    const editor = await screen.findByRole("textbox", { name: "Isi email" });
    editor.innerHTML = "<p>Halo semua</p>";
    editor.tabIndex = 0; // jsdom tidak memfokus contenteditable
    editor.focus();
    const teks = editor.querySelector("p")!.firstChild!;
    window.getSelection()!.collapse(teks, 4);
    pintas(editor);
    window.getSelection()!.removeAllRanges();
    tekan("Escape");
    expect(document.activeElement).toBe(editor);
    expect(window.getSelection()!.anchorNode).toBe(teks);
    expect(window.getSelection()!.anchorOffset).toBe(4);
  });
});

describe("tindakan email dari palet", () => {
  it("arsip bisa diurungkan", async () => {
    const { backend } = await buka();
    fireEvent.click(card(PENAWARAN));
    jalankan("Arsipkan");
    await waitFor(async () => expect(await di(backend, "archive")).toContain(PENAWARAN));
    fireEvent.click(await screen.findByRole("button", { name: "Urungkan" }));
    await waitFor(async () => expect(await di(backend, "inbox")).toContain(PENAWARAN));
  });

  it("arsip dari hasil pencarian di folder lain juga bisa diurungkan", async () => {
    const { backend } = await buka();
    const subjek = () => [...document.querySelectorAll(".card-subject")].map((x) => x.textContent);
    jalankan("Junk");
    await waitFor(() => expect(subjek()).not.toContain(PENAWARAN));
    fireEvent.change(document.querySelector("#search")!, { target: { value: "penawaran" } });
    await waitFor(() => expect(subjek()).toContain(PENAWARAN));
    fireEvent.click(card(PENAWARAN));
    jalankan("Arsipkan");
    await waitFor(async () => expect(await di(backend, "archive")).toContain(PENAWARAN));
    expect(subjek()).not.toContain(PENAWARAN);
    fireEvent.click(await screen.findByRole("button", { name: "Urungkan" }));
    await waitFor(async () => expect(await di(backend, "inbox")).toContain(PENAWARAN));
  });

  it("beberapa email yang dicentang: pindah, tanpa balas", async () => {
    const { backend } = await buka();
    const semua = await di(backend, "inbox");
    fireEvent.keyDown(document.body, { key: "a", metaKey: true });
    pintas();
    expect(isi()).not.toContain("Balas");
    expect(within(palet()!).getByText(/email dipilih$/)).toBeTruthy();
    tekan("Escape");
    jalankan("Pindahkan ke Klien");
    await waitFor(async () => expect((await di(backend, "f-klien")).length).toBeGreaterThan(1));
    expect(semua).toEqual(expect.arrayContaining(await di(backend, "f-klien")));
  });

  it("beri dan lepas label", async () => {
    const { backend } = await buka();
    const punya = async () => (await backend.snapshot({ mailbox: null })).emails.find((m) => m.id === "m1")!.keywords?.includes("$label-penting") ?? false;
    fireEvent.click(card(PENAWARAN));
    jalankan("Beri label Penting");
    await waitFor(async () => expect(await punya()).toBe(true));
    await waitFor(() => expect(card(PENAWARAN).textContent).toContain("Penting"));
    jalankan("Lepas label Penting");
    await waitFor(async () => expect(await punya()).toBe(false));
  });

  it("di Sampah hanya meminta konfirmasi, walau dijalankan dua kali", async () => {
    const { backend } = await buka();
    await backend.actionBulk("move", ["m1"], undefined, "trash");
    const satu = vi.spyOn(backend, "action");
    const banyak = vi.spyOn(backend, "actionBulk");
    jalankan("Sampah");
    await waitFor(() => expect(document.querySelector(".list-head h2")?.textContent).toBe("Sampah"));
    fireEvent.click(await waitFor(() => card(PENAWARAN)));
    jalankan("Hapus");
    jalankan("Hapus");
    expect(screen.getByRole("button", { name: "Hapus permanen?" })).toBeTruthy();
    fireEvent.click(screen.getByLabelText(`Pilih ${PENAWARAN}`));
    jalankan("Hapus");
    expect(screen.getByRole("button", { name: "Ya, hapus permanen" })).toBeTruthy();
    expect([...satu.mock.calls, ...banyak.mock.calls].filter((c) => c[0] === "destroy")).toEqual([]);
    expect(await di(backend, "trash")).toContain(PENAWARAN);
  });
});

describe("palet di kotak masuk gabungan", () => {
  async function gabungan() {
    const { backend } = await buka();
    jalankan("Semua kotak masuk");
    await screen.findByText(PIKET);
    return { backend, work: backend.forAccount!(WORK) };
  }

  it("hapus dan pindah mengenai akun pemilik email saja", async () => {
    const { backend, work } = await gabungan();
    const milikSendiri = await di(backend, "inbox");
    fireEvent.click(card(PIKET));
    jalankan("Hapus");
    await waitFor(async () => expect(await di(work, "trash")).toContain(PIKET));
    fireEvent.click(await screen.findByRole("button", { name: "Urungkan" }));
    await waitFor(async () => expect(await di(work, "inbox")).toContain(PIKET));
    fireEvent.click(await waitFor(() => card(PIKET)));
    jalankan("Pindahkan ke Klien");
    await waitFor(async () => expect(await di(work, "f-klien")).toContain(PIKET));
    expect(await di(backend, "inbox")).toEqual(milikSendiri);
    expect(await di(backend, "f-klien")).not.toContain(PIKET);
  });

  it("balasan ditulis dari akun pemilik email", async () => {
    await gabungan();
    fireEvent.click(card(PIKET));
    await screen.findByRole("button", { name: "Opsi lainnya" });
    jalankan("Balas");
    expect(await screen.findByText(`dari ${WORK}`)).toBeTruthy();
    expect(screen.getByDisplayValue(`Re: ${PIKET}`)).toBeTruthy();
  });

  it("email dari beberapa akun: arsip ke akun masing-masing, tanpa pindah folder dan label", async () => {
    const { backend, work } = await gabungan();
    fireEvent.click(screen.getByLabelText(`Pilih ${PIKET}`));
    fireEvent.click(screen.getByLabelText(`Pilih ${PENAWARAN}`));
    pintas();
    ketik("pindahkan");
    expect(isi()).not.toContain("Pindahkan ke Klien");
    ketik("beri label");
    expect(isi()).not.toContain("Beri label Penting");
    tekan("Escape");
    jalankan("Arsipkan");
    await waitFor(async () => expect(await di(work, "archive")).toContain(PIKET));
    expect(await di(backend, "archive")).toContain(PENAWARAN);
    expect(await di(backend, "archive")).not.toContain(PIKET);
  });
});
