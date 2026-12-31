import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Folder } from "../data/backend";
import { FolderRow } from "./FolderRow";

const buatan: Folder = { id: "f1", name: "Proyek", role: null, unread: 2, total: 5 };
const sistem: Folder = { id: "inbox", name: "Kotak Masuk", role: "inbox", unread: 3, total: 9 };

function setup(folder: Folder = buatan, over: { onRename?: () => Promise<void>; onDelete?: () => Promise<void> } = {}) {
  const props = {
    folder,
    active: false,
    onOpen: vi.fn(),
    onRename: vi.fn(over.onRename ?? (async () => {})),
    onDelete: vi.fn(over.onDelete ?? (async () => {})),
  };
  render(<FolderRow {...props} />);
  return props;
}

describe("FolderRow", () => {
  it("membuka folder saat baris diklik", () => {
    const props = setup();
    fireEvent.click(screen.getByRole("button", { name: /^Proyek/ }));
    expect(props.onOpen).toHaveBeenCalled();
  });

  it("mengubah nama dengan Enter", async () => {
    const props = setup();
    fireEvent.click(screen.getByLabelText("Menu Proyek"));
    fireEvent.click(screen.getByText("Ubah nama"));
    const input = screen.getByLabelText("Nama folder");
    fireEvent.change(input, { target: { value: "Proyek Baru" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(props.onRename).toHaveBeenCalledWith("Proyek Baru"));
  });

  it("membatalkan ubah nama dengan Escape", () => {
    const props = setup();
    fireEvent.click(screen.getByLabelText("Menu Proyek"));
    fireEvent.click(screen.getByText("Ubah nama"));
    const input = screen.getByLabelText("Nama folder");
    fireEvent.change(input, { target: { value: "Lain" } });
    fireEvent.keyDown(input, { key: "Escape" });
    expect(screen.queryByLabelText("Nama folder")).toBeNull();
    expect(props.onRename).not.toHaveBeenCalled();
  });

  it("menampilkan galat validasi dari pemanggil", async () => {
    setup(buatan, { onRename: async () => { throw "Nama folder harus diisi"; } });
    fireEvent.click(screen.getByLabelText("Menu Proyek"));
    fireEvent.click(screen.getByText("Ubah nama"));
    const input = screen.getByLabelText("Nama folder");
    fireEvent.change(input, { target: { value: "X" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Nama folder harus diisi"));
  });

  it("menolak nama kosong tanpa memanggil pemanggil", () => {
    const props = setup();
    fireEvent.click(screen.getByLabelText("Menu Proyek"));
    fireEvent.click(screen.getByText("Ubah nama"));
    const input = screen.getByLabelText("Nama folder");
    fireEvent.change(input, { target: { value: "   " } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.getByRole("alert").textContent).toBe("Nama folder harus diisi");
    expect(props.onRename).not.toHaveBeenCalled();
  });

  it("hapus butuh dua langkah", async () => {
    const props = setup();
    fireEvent.click(screen.getByLabelText("Menu Proyek"));
    fireEvent.click(screen.getByText("Hapus"));
    expect(props.onDelete).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("Ya"));
    await waitFor(() => expect(props.onDelete).toHaveBeenCalledTimes(1));
  });

  it("konfirmasi hapus menyebut nama folder dan jumlah emailnya", () => {
    setup();
    fireEvent.click(screen.getByLabelText("Menu Proyek"));
    fireEvent.click(screen.getByText("Hapus"));
    expect(screen.getByText("Hapus folder Proyek?")).toBeTruthy();
    expect(screen.getByText(/berisi 5 email/)).toBeTruthy();
  });

  it("folder sistem tidak punya menu", () => {
    setup(sistem);
    expect(screen.queryByLabelText(/Menu/)).toBeNull();
  });
});
