import { describe, expect, it } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Mailbox } from "./Mailbox";

async function bukaEmail() {
  const backend = demoBackend();
  render(<Mailbox backend={backend} onAccount={() => {}} />);
  fireEvent.click(await screen.findByText("Penawaran proyek migrasi email"));
  await screen.findByRole("button", { name: "Opsi lainnya" });
  fireEvent.click(screen.getByRole("button", { name: "Opsi lainnya" }));
  return backend;
}

describe("tugas dan catatan dari email", () => {
  it("Buat tugas menyimpan tugas tertaut lalu membukanya di Tugas", async () => {
    const backend = await bukaEmail();
    fireEvent.click(await screen.findByRole("button", { name: "Buat tugas" }));
    await waitFor(() => expect(document.querySelector(".tasks")).not.toBeNull());
    const all = await backend.tasks();
    const made = all.find((x) => x.title === "Penawaran proyek migrasi email" && x.emailId === "penawaran-0412@contoh.test");
    expect(made?.notes).toMatch(/^Dari: Budi Santoso <budi@contoh\.test>/);
    await waitFor(() => expect(document.querySelector(".task-row.selected")?.textContent).toContain("Penawaran proyek migrasi email"));
    // Pindah layar lalu kembali: tugas itu tidak dibuka lagi.
    fireEvent.click(screen.getByRole("button", { name: "Email" }));
    fireEvent.click(screen.getByRole("button", { name: "Tugas" }));
    await waitFor(() => expect(document.querySelector(".tasks")).not.toBeNull());
    expect(document.querySelector(".task-row.selected")).toBeNull();
  });

  it("Buat catatan menyalin subjek dan teks email", async () => {
    const backend = await bukaEmail();
    fireEvent.click(await screen.findByRole("button", { name: "Buat catatan" }));
    await waitFor(() => expect(document.querySelector(".notes")).not.toBeNull());
    const n = (await backend.notes()).find((x) => x.html.startsWith("<div>Penawaran proyek migrasi email</div>"));
    expect(n?.html).toContain("Berikut penawaran untuk proyek migrasi email");
  });

  it("Buka email dari tugas menampilkan email asalnya", async () => {
    const backend = demoBackend();
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    await screen.findByText("Penawaran proyek migrasi email");
    fireEvent.click(screen.getByRole("button", { name: "Tugas" }));
    fireEvent.click(await screen.findByRole("button", { name: /^Semua(?! kotak)/ }));
    fireEvent.click(await screen.findByText(/Kirim revisi penawaran|Send the revised quote/));
    fireEvent.click(await screen.findByRole("button", { name: /Buka email/ }));
    await waitFor(() => expect(document.querySelector(".reader .subject")?.textContent).toBe("Penawaran proyek migrasi email"));
  });

  it("Message-ID yang tidak ada memberi pesan jelas", async () => {
    const backend = demoBackend();
    await expect(backend.openByMessageId("<tidak@ada>")).rejects.toBe("Email asal tidak ditemukan");
  });
});

describe("balasan dan tautan", () => {
  async function buka(ubah: (m: import("../data/backend").Email) => import("../data/backend").Email, html?: string) {
    const backend = demoBackend();
    const snapshot = backend.snapshot.bind(backend);
    backend.snapshot = async (...a) => { const s = await snapshot(...a); return { ...s, emails: s.emails.map((m) => (m.subject === "Penawaran proyek migrasi email" ? ubah(m) : m)) }; };
    if (html) { const open = backend.open.bind(backend); backend.open = async (...a) => ({ ...(await open(...a)), html }); }
    render(<Mailbox backend={backend} onAccount={() => {}} />);
    fireEvent.click(await screen.findByText("Penawaran proyek migrasi email"));
    await screen.findByTitle("Isi email");
    return backend;
  }

  it("email yang dikirim dari alamat lain milik sendiri dibalas ke penerimanya, dari alamat yang sama", async () => {
    await buka((m) => ({ ...m, fromEmail: "it@lettra.test", to: "budi@contoh.test", cc: "", replyTo: "" }));
    fireEvent.click(screen.getByRole("button", { name: "Balas" }));
    const d = await screen.findByRole("dialog", { name: "Email baru" });
    expect(d.querySelector("[aria-label='Hapus budi@contoh.test']")).not.toBeNull();
    expect(d.querySelector("[aria-label='Hapus it@lettra.test']")).toBeNull();
    await waitFor(() => expect((screen.getByLabelText("Dari") as HTMLSelectElement).value).toBe("id2"));
  });

  it("klik tautan yang teksnya menyebut situs lain ditanyakan dulu", async () => {
    const backend = await buka((m) => m);
    const opened: string[] = [];
    backend.openLink = async (url) => { opened.push(url); };
    const frame = screen.getByTitle("Isi email") as HTMLIFrameElement;
    const klik = (text: string) => act(() => { window.dispatchEvent(new MessageEvent("message", { data: { lettra: "link", href: "https://jahat.test/login", text }, source: frame.contentWindow })); });
    klik("https://bank.test/login");
    expect(opened).toEqual([]);
    expect(await screen.findByText("Tautan ini mencurigakan. Tetap buka?")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Batal" }));
    klik("Masuk ke akun");
    expect(opened).toEqual(["https://jahat.test/login"]);
  });
});
