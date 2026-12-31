import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { AdvancedSearch } from "./AdvancedSearch";

const folders = [{ id: "sent1", name: "Terkirim", role: "sent", unread: 0, total: 0 }];
const labels = [{ id: "proyek", name: "Proyek", color: "#4f6bed" }];

function setup() {
  const onApply = vi.fn();
  render(<AdvancedSearch initial={{ text: "" }} folders={folders} labels={labels} onApply={onApply} onClose={() => {}} />);
  return onApply;
}

describe("AdvancedSearch", () => {
  it("menerjemahkan isian menjadi query", () => {
    const onApply = setup();
    fireEvent.change(screen.getByLabelText("Dari"), { target: { value: "budi" } });
    fireEvent.change(screen.getByLabelText("Subjek"), { target: { value: "rapat mingguan" } });
    fireEvent.change(screen.getByLabelText("Folder"), { target: { value: "sent" } });
    fireEvent.click(screen.getByLabelText("Ada lampiran"));
    fireEvent.click(screen.getByRole("button", { name: "Terapkan" }));
    const hasil = onApply.mock.calls[0][0] as string;
    expect(hasil).toContain("from:budi");
    expect(hasil).toContain('subject:"rapat mingguan"');
    expect(hasil).toContain("in:sent");
    expect(hasil).toContain("has:attachment");
  });

  it("label dan tanggal ikut", () => {
    const onApply = setup();
    fireEvent.change(screen.getByLabelText("Label"), { target: { value: "proyek" } });
    fireEvent.change(screen.getByLabelText("Tanggal dari"), { target: { value: "2026-11-01" } });
    fireEvent.click(screen.getByRole("button", { name: "Terapkan" }));
    const hasil = onApply.mock.calls[0][0] as string;
    expect(hasil).toContain("label:proyek");
    expect(hasil).toContain("after:2026-11-01");
  });

  it("Tanggal sampai memuat hari yang dipilih, dan tampil sama saat dibuka lagi", () => {
    const onApply = setup();
    fireEvent.change(screen.getByLabelText("Tanggal sampai"), { target: { value: "2026-12-31" } });
    expect(screen.getByLabelText("Tanggal sampai")).toHaveProperty("value", "2026-12-31");
    fireEvent.click(screen.getByRole("button", { name: "Terapkan" }));
    expect(onApply).toHaveBeenCalledWith("before:2027-01-01");
  });

  it("tanggal ketikan yang tidak ada tidak merusak dialog", () => {
    render(<AdvancedSearch initial={{ text: "", before: "2026-13-45" }} folders={folders} labels={labels} onApply={() => {}} onClose={() => {}} />);
    expect(screen.getByLabelText("Tanggal sampai")).toHaveProperty("value", "");
  });

  it("isian awal dipakai", () => {
    render(<AdvancedSearch initial={{ text: "rapat", unread: true }} folders={folders} labels={labels} onApply={() => {}} onClose={() => {}} />);
    expect(screen.getByLabelText("Kata")).toHaveProperty("value", "rapat");
    expect((screen.getByLabelText("Belum dibaca") as HTMLInputElement).checked).toBe(true);
  });

  it("menutup saat Esc ditekan", () => {
    const onClose = vi.fn();
    render(<AdvancedSearch initial={{ text: "" }} folders={folders} labels={labels} onApply={() => {}} onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
