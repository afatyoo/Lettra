import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { LabelMenu } from "./LabelMenu";

const labels = [
  { id: "proyek", name: "Proyek", color: "#4f6bed" },
  { id: "penting", name: "Penting", color: "#d1435b" },
];

describe("LabelMenu", () => {
  it("menandai label yang sudah dipakai", () => {
    render(<LabelMenu labels={labels} selected={["proyek"]} onToggle={() => {}} onCreate={async () => {}} onClose={() => {}} />);
    expect((screen.getByLabelText("Proyek") as HTMLInputElement).checked).toBe(true);
    expect((screen.getByLabelText("Penting") as HTMLInputElement).checked).toBe(false);
  });

  it("mengubah label memanggil onToggle", () => {
    const onToggle = vi.fn();
    render(<LabelMenu labels={labels} selected={[]} onToggle={onToggle} onCreate={async () => {}} onClose={() => {}} />);
    fireEvent.click(screen.getByLabelText("Penting"));
    expect(onToggle).toHaveBeenCalledWith("penting", true);
  });

  it("label baru tanpa nama ditolak", async () => {
    const onCreate = vi.fn(async () => {});
    render(<LabelMenu labels={[]} selected={[]} onToggle={() => {}} onCreate={onCreate} onClose={() => {}} />);
    fireEvent.click(screen.getByText("Label baru…"));
    fireEvent.click(screen.getByText("Simpan"));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Nama label harus diisi"));
    expect(onCreate).not.toHaveBeenCalled();
  });

  it("label baru memakai warna yang dipilih", async () => {
    const onCreate = vi.fn(async () => {});
    render(<LabelMenu labels={[]} selected={[]} onToggle={() => {}} onCreate={onCreate} onClose={() => {}} />);
    fireEvent.click(screen.getByText("Label baru…"));
    fireEvent.change(screen.getByLabelText("Nama label baru"), { target: { value: "Klien A" } });
    fireEvent.click(screen.getByLabelText("Warna #2f9e6e"));
    fireEvent.click(screen.getByText("Simpan"));
    await waitFor(() => expect(onCreate).toHaveBeenCalledWith("Klien A", "#2f9e6e"));
  });

  it("menutup saat Esc ditekan", () => {
    const onClose = vi.fn();
    render(<LabelMenu labels={labels} selected={[]} onToggle={() => {}} onCreate={async () => {}} onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
