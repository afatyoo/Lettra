import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { demoBackend, type Backend } from "../data/backend";
import { Mailbox } from "./Mailbox";

const M1 = "Penawaran proyek migrasi email";
const M2 = "Jadwal rapat mingguan";
const card = (text: string) => screen.queryAllByText(text).map((x) => x.closest<HTMLElement>(".card")).find(Boolean);
const opened = () => document.querySelector(".card.selected .card-subject")?.textContent;
const press = (key: string) => fireEvent.keyDown(document.body, { key });
const toolbar = () => within(document.querySelector<HTMLElement>(".tools")!);

async function buka(backend: Backend = demoBackend()) {
  render(<Mailbox backend={backend} onAccount={() => {}} />);
  await waitFor(() => expect(card(M1)).toBeTruthy());
  return backend;
}

describe("membereskan email", () => {
  beforeEach(() => localStorage.clear());

  it("setelah arsip, email berikutnya terbuka dan arsipnya bisa diurungkan", async () => {
    await buka();
    fireEvent.click(card(M1)!);
    press("e");
    await waitFor(() => expect(card(M1)).toBeUndefined());
    expect(opened()).toBe(M2);
    fireEvent.click(screen.getByRole("button", { name: "Urungkan" }));
    await waitFor(() => expect(card(M1)).toBeTruthy());
    expect(screen.queryByRole("button", { name: "Urungkan" })).toBeNull();
  });

  it("Esc di kotak cari mengosongkan pencarian, lalu melepas kotaknya", async () => {
    await buka();
    const box = document.getElementById("search") as HTMLInputElement;
    box.focus();
    fireEvent.change(box, { target: { value: "rapat" } });
    fireEvent.keyDown(box, { key: "Escape" });
    expect(box.value).toBe("");
    expect(document.activeElement).toBe(box);
    fireEvent.keyDown(box, { key: "Escape" });
    expect(document.activeElement).not.toBe(box);
  });

  it("tombol di atas panel baca juga bisa diurungkan", async () => {
    await buka();
    fireEvent.click(card(M1)!);
    fireEvent.click(toolbar().getByTitle("Hapus"));
    await waitFor(() => expect(card(M1)).toBeUndefined());
    expect(screen.getByRole("button", { name: "Urungkan" })).toBeTruthy();
  });

  it("bisa diatur kembali ke daftar", async () => {
    localStorage.setItem("lettra.listView", JSON.stringify({ after: "list" }));
    await buka();
    fireEvent.click(card(M1)!);
    press("e");
    await waitFor(() => expect(card(M1)).toBeUndefined());
    expect(opened()).toBeUndefined();
  });

  it("email terakhir di daftar mundur ke yang sebelumnya", async () => {
    await buka();
    const subjects = [...document.querySelectorAll(".card-subject")].map((x) => x.textContent!);
    fireEvent.click(card(subjects.at(-1)!)!);
    press("e");
    await waitFor(() => expect(card(subjects.at(-1)!)).toBeUndefined());
    expect(opened()).toBe(subjects.at(-2));
  });

  it("tombol cepat di baris mengarsipkan tanpa membuka email", async () => {
    await buka();
    fireEvent.click(within(card(M2)!).getByRole("button", { name: "Arsipkan" }));
    await waitFor(() => expect(card(M2)).toBeUndefined());
    expect(opened()).toBeUndefined();
  });

  it("baris percakapan dipindah seluruhnya, tapi hanya yang ada di folder itu", async () => {
    const backend = demoBackend();
    const asli = backend.snapshot.bind(backend);
    backend.snapshot = async (q) => {
      const s = await asli(q);
      const m = s.emails.find((x) => x.subject === M1);
      return m ? { ...s, emails: [...s.emails,
        { ...m, id: "lama", receivedAt: "2020-01-01T00:00:00Z" },
        { ...m, id: "balasan", receivedAt: "2020-01-01T00:00:00Z", mailboxIds: ["sent"] }] } : s;
    };
    const bulk = vi.spyOn(backend, "actionBulk");
    await buka(backend);
    fireEvent.click(card(M1)!);
    press("e");
    expect(bulk).toHaveBeenCalledWith("move", ["m1", "lama"], undefined, "archive");
  });

  it("menghapus di Sampah bertanya dulu, dan Batal tidak menghapus apa pun", async () => {
    const backend = await buka();
    await backend.action("move", "m1", undefined, "trash");
    fireEvent.click(screen.getByTitle("Sampah"));
    await waitFor(() => expect(card(M1)).toBeTruthy());
    const bulk = vi.spyOn(backend, "actionBulk");
    fireEvent.click(card(M1)!);
    press("Delete");
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Batal" }));
    expect(bulk).not.toHaveBeenCalled();
    press("Delete");
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Ya, hapus permanen" }));
    await waitFor(() => expect(card(M1)).toBeUndefined());
  });

  it("mengosongkan Sampah bertanya dulu", async () => {
    const backend = await buka();
    const kosong = vi.spyOn(backend, "emptyFolder");
    fireEvent.contextMenu(screen.getByTitle("Sampah"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Kosongkan/ }));
    expect(kosong).not.toHaveBeenCalled();
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Ya, hapus permanen" }));
    expect(kosong).toHaveBeenCalledWith("trash");
  });

  it("pintasan tetap jalan setelah mencentang baris", async () => {
    await buka();
    const box = within(card(M2)!).getByRole("checkbox");
    fireEvent.click(box);
    fireEvent.keyDown(box, { key: "e" });
    await waitFor(() => expect(card(M2)).toBeUndefined());
  });

  it("Esc menutup jendela tulis", async () => {
    await buka();
    fireEvent.click(screen.getByRole("button", { name: /Email baru|Tulis/ }));
    fireEvent.keyDown(await screen.findByLabelText("Kepada"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Email baru" })).toBeNull());
  });

  const pilih = (text: string) => fireEvent.click(within(card(text)!).getByRole("checkbox"));
  const panel = () => within(document.querySelector<HTMLElement>(".selection-panel")!);
  const cari = async (q: string) => {
    fireEvent.change(document.querySelector("#search")!, { target: { value: q } });
    await waitFor(() => expect(document.querySelectorAll(".card").length).toBeGreaterThan(0));
  };

  it("hapus dari hasil pencarian di Sampah menurut tempat email yang sebenarnya", async () => {
    const backend = await buka();
    await backend.action("move", "m1", undefined, "trash");
    fireEvent.click(screen.getByTitle("Sampah"));
    await waitFor(() => expect(card(M1)).toBeTruthy());
    await cari("a");
    await waitFor(() => expect(card(M2)).toBeTruthy());
    const bulk = vi.spyOn(backend, "actionBulk");
    pilih(M1); pilih(M2);
    fireEvent.click(panel().getByText("Hapus"));
    expect(bulk).not.toHaveBeenCalled();
    const tanya = within(screen.getByRole("alertdialog"));
    expect(tanya.getByText("1 email di Sampah akan dihapus permanen dan tidak bisa diurungkan. 1 email lain dipindahkan ke Sampah.")).toBeTruthy();
    fireEvent.click(tanya.getByRole("button", { name: "Ya, hapus permanen" }));
    expect(bulk.mock.calls.map(([kind, ids, , mailbox]) => [kind, ids, mailbox])).toEqual([["destroy", ["m1"], undefined], ["move", ["m2"], "trash"]]);
  });

  it("persetujuan hapus tertutup saat folder berganti", async () => {
    const backend = await buka();
    await backend.action("move", "m1", undefined, "trash");
    fireEvent.click(screen.getByTitle("Sampah"));
    await waitFor(() => expect(card(M1)).toBeTruthy());
    pilih(M1);
    fireEvent.click(panel().getByText("Hapus"));
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    fireEvent.click(screen.getByTitle("Kotak Masuk"));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("klik kanan satu email lalu klik email lain: yang dihapus email yang terbuka", async () => {
    const backend = await buka();
    const bulk = vi.spyOn(backend, "actionBulk");
    fireEvent.contextMenu(card(M1)!);
    press("Escape");
    fireEvent.click(card(M2)!);
    expect(document.querySelector(".reader .subject")?.textContent).toBe(M2);
    press("Delete");
    expect(bulk).toHaveBeenCalledWith("move", ["m2"], undefined, "trash");
  });

  it("pintasan tidak mengenai email di belakang dialog, tapi Esc tetap menutupnya", async () => {
    const backend = await buka();
    const bulk = vi.spyOn(backend, "actionBulk");
    fireEvent.click(card(M1)!);
    fireEvent.click(screen.getByTitle("Pengaturan"));
    const dialog = await screen.findByRole("dialog", { name: "Pengaturan" });
    fireEvent.keyDown(dialog, { key: "e" });
    fireEvent.keyDown(dialog, { key: "a", metaKey: true });
    expect(bulk).not.toHaveBeenCalled();
    expect(document.querySelector(".selection-panel")).toBeNull();
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Pengaturan" })).toBeNull());
    press("e");
    expect(bulk).toHaveBeenCalledWith("move", ["m1"], undefined, "archive");
  });

  it("jendela tulis tidak menahan pintasan umum", async () => {
    await buka();
    fireEvent.keyDown(document.body, { key: "n", metaKey: true });
    await screen.findByRole("dialog", { name: "Email baru" });
    fireEvent.keyDown(document.body, { key: "k", metaKey: true });
    expect(document.activeElement?.id).toBe("search");
  });

  it("menandai baris percakapan dibaca mengenai semua emailnya", async () => {
    const backend = demoBackend();
    const asli = backend.snapshot.bind(backend);
    backend.snapshot = async (...a) => { const s = await asli(...a); return { ...s, emails: s.emails.map((m) => (m.id === "m2" ? { ...m, threadId: M1 } : m)) }; };
    await backend.actionBulk("seen", ["m1", "m2"], false);
    await buka(backend);
    pilih(M1);
    fireEvent.click(panel().getByText("Tandai dibaca"));
    await waitFor(() => expect(card(M1)!.className).not.toContain("unread"));
  });

  it("email bisa diseret ke folder buatan sendiri", async () => {
    const backend = await buka();
    const bulk = vi.spyOn(backend, "actionBulk");
    const baris = screen.getByTitle("Klien");
    fireEvent.dragOver(baris);
    expect(baris.className).toContain("drop");
    fireEvent.drop(baris, { dataTransfer: { getData: () => JSON.stringify(["m2"]) } });
    expect(bulk).toHaveBeenCalledWith("move", ["m2"], undefined, "f-klien");
  });
});
