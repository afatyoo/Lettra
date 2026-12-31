import { describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, PstFolder } from "../data/backend";
import { PstImport } from "./PstImport";

const folders: PstFolder[] = [
  { id: "Inbox", name: "Inbox", depth: 0, count: 3, mail: true },
  { id: "Inbox/Proyek", name: "Proyek", depth: 1, count: 2, mail: true },
  { id: "Kosong", name: "Kosong", depth: 0, count: 0, mail: true },
  { id: "Contacts", name: "Contacts", depth: 0, count: 5, mail: false },
];

function setup(over: Partial<Backend> = {}) {
  const backend = {
    pstPick: vi.fn(async () => "/x/arsip.pst"),
    pstScan: vi.fn(async () => folders),
    snapshot: vi.fn(async () => ({ folders: [{ id: "inbox", name: "Inbox", unread: 0, total: 0 }, { id: "arsip", name: "Arsip", role: null, unread: 0, total: 0 }], emails: [], outbox: [], addresses: [] })),
    pstImport: vi.fn(async (_p: string, f: string[], _d: unknown, on: (p: { done: number; failed: number; total: number; folder: string }) => void) => {
      on({ done: 1, failed: 0, total: 5, folder: "Inbox" });
      return { imported: f.length, failed: 0, skipped: 1, cancelled: false, error: null };
    }),
    pstCancel: vi.fn(async () => {}),
    ...over,
  } as unknown as Backend;
  render(<PstImport backend={backend} />);
  return backend;
}

describe("PstImport", () => {
  it("lists mail folders, preselects non-empty ones, and imports the selection", async () => {
    const backend = setup();
    fireEvent.click(screen.getByText("Pilih berkas .pst"));
    await screen.findByText("arsip.pst");
    expect(screen.queryByText("Contacts")).toBeNull();
    expect(screen.getByText("Jurnal belum ikut diimpor. Kontak masuk ke buku alamat, acara ke kalender utama, tugas ke Tugas, catatan ke Catatan.")).toBeTruthy();
    const kosong = screen.getByLabelText(/^Kosong/) as HTMLInputElement;
    expect(kosong.checked).toBe(false);
    fireEvent.click(screen.getByLabelText(/^Proyek/));
    fireEvent.click(screen.getByText("Impor 3 item"));
    await screen.findByText(/1 email diimpor\./);
    expect(backend.pstImport).toHaveBeenCalledWith("/x/arsip.pst", ["Inbox"], {}, expect.any(Function));
    expect(screen.getByRole("status").textContent).toContain("1 item jenis lain dilewati.");
  });

  it("imports into an existing folder or a named new folder", async () => {
    const backend = setup();
    fireEvent.click(screen.getByText("Pilih berkas .pst"));
    await screen.findByText("arsip.pst");
    fireEvent.click(screen.getByLabelText("Folder baru dengan nama"));
    const tombol = screen.getByText("Impor 5 item") as HTMLButtonElement;
    expect(tombol.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("Nama folder baru"), { target: { value: "Arsip Lama" } });
    fireEvent.click(screen.getByLabelText("Folder yang sudah ada"));
    fireEvent.change(await screen.findByLabelText("Folder tujuan"), { target: { value: "arsip" } });
    fireEvent.click(screen.getByText("Impor 5 item"));
    await screen.findByRole("status");
    expect(backend.pstImport).toHaveBeenCalledWith("/x/arsip.pst", ["Inbox", "Inbox/Proyek"], { target: "arsip" }, expect.any(Function));
  });

  it("lists Tasks and Notes folders with their kind and shows their counts", async () => {
    const backend = setup({
      pstScan: vi.fn(async () => [
        { id: "Tasks", name: "Tasks", depth: 0, count: 4, mail: false, kind: "tasks" },
        { id: "Notes", name: "Notes", depth: 0, count: 2, mail: false, kind: "notes" },
        { id: "Journal", name: "Journal", depth: 0, count: 1, mail: false, kind: "other" },
      ] as PstFolder[]),
      pstImport: vi.fn(async () => ({ imported: 0, failed: 1, skipped: 1, cancelled: false, error: null, tasks: 3, notes: 1, duplicates: 1 })),
    });
    fireEvent.click(screen.getByText("Pilih berkas .pst"));
    await screen.findByText("arsip.pst");
    expect(screen.getByText("(tugas)")).toBeTruthy();
    expect(screen.getByText("(catatan)")).toBeTruthy();
    expect(screen.queryByText("Journal")).toBeNull();
    expect(screen.queryByText("Simpan di")).toBeNull();
    fireEvent.click(screen.getByText("Impor 6 item"));
    const status = await screen.findByRole("status");
    expect(backend.pstImport).toHaveBeenCalledWith("/x/arsip.pst", ["Tasks", "Notes"], {}, expect.any(Function));
    expect(status.textContent).toContain("3 tugas masuk.");
    expect(status.textContent).toContain("1 catatan masuk.");
    expect(status.textContent).toContain("1 gagal.");
  });

  it("does nothing when the picker is cancelled", async () => {
    const backend = setup({ pstPick: vi.fn(async () => null) });
    fireEvent.click(screen.getByText("Pilih berkas .pst"));
    await waitFor(() => expect(backend.pstPick).toHaveBeenCalled());
    expect(backend.pstScan).not.toHaveBeenCalled();
  });

  it("shows a scan error", async () => {
    setup({ pstScan: vi.fn(async () => { throw "Folder tidak ada di berkas PST"; }) });
    fireEvent.click(screen.getByText("Pilih berkas .pst"));
    expect((await screen.findByRole("alert")).textContent).toContain("Folder tidak ada");
  });
});

describe("PstImport, layar ditutup selama impor", () => {
  it("kemajuan dan tombol Batal ada lagi, lalu hasilnya tampil", async () => {
    let selesai!: (r: unknown) => void;
    const pstImport = vi.fn(() => new Promise((r) => { selesai = r; }));
    const backend = setup({ pstImport } as unknown as Partial<Backend>);
    fireEvent.click(screen.getByText("Pilih berkas .pst"));
    fireEvent.click(await screen.findByText("Impor 5 item"));
    await screen.findByRole("button", { name: "Batal" });
    cleanup();
    const lagi = render(<PstImport backend={backend} />);
    fireEvent.click(screen.getByRole("button", { name: "Batal" }));
    expect(backend.pstCancel).toHaveBeenCalled();
    expect((screen.getByRole("button", { name: "Pilih berkas lain" }) as HTMLButtonElement).disabled).toBe(true);
    lagi.unmount();
    await act(async () => selesai({ imported: 4, failed: 1, skipped: 0, cancelled: false, error: null }));
    const akhir = render(<PstImport backend={backend} />);
    expect(screen.getByRole("status").textContent).toContain("1 gagal.");
    akhir.unmount();
    render(<PstImport backend={backend} />);
    expect(screen.queryByRole("status")).toBeNull();
  });
});
