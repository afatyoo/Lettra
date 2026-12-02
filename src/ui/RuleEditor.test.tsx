import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { Rule } from "../data/backend";
import { RuleEditor } from "./RuleEditor";

const folders = [
  { id: "f1", name: "Kerja", role: null, unread: 0, total: 0 },
  { id: "f2", name: "Junk", role: "junk", unread: 0, total: 0 },
];
const labels = [{ id: "penting", name: "Penting", color: "#d1435b" }];

const kosong: Rule = { id: "r1", name: "", enabled: true, matchAll: true, conditions: [], actions: [], stop: false };

function setup(rule: Rule = kosong) {
  const onSave = vi.fn();
  render(<RuleEditor rule={rule} folders={folders} labels={labels} onSave={onSave} onClose={() => {}} />);
  return onSave;
}

describe("RuleEditor", () => {
  it("menambah dan menghapus baris syarat", () => {
    setup();
    fireEvent.click(screen.getByText("Tambah syarat"));
    expect(screen.getByLabelText("Jenis syarat 1")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Nilai syarat 1"), { target: { value: "bos@x.test" } });
    fireEvent.click(screen.getByLabelText("Hapus syarat 1"));
    expect(screen.queryByLabelText("Jenis syarat 1")).toBeNull();
  });

  it("menolak aturan tanpa nama", () => {
    const onSave = setup();
    fireEvent.click(screen.getByText("Tambah syarat"));
    fireEvent.change(screen.getByLabelText("Nilai syarat 1"), { target: { value: "x" } });
    fireEvent.click(screen.getByText("Tambah tindakan"));
    fireEvent.change(screen.getByLabelText("Folder tindakan 1"), { target: { value: "Kerja" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan aturan" }));
    expect(screen.getByRole("alert").textContent).toBe("Nama aturan harus diisi");
    expect(onSave).not.toHaveBeenCalled();
  });

  it("menyimpan dengan bentuk data yang benar", () => {
    const onSave = setup();
    fireEvent.change(screen.getByLabelText("Nama aturan"), { target: { value: "Dari bos" } });
    fireEvent.click(screen.getByText("Tambah syarat"));
    fireEvent.change(screen.getByLabelText("Jenis syarat 1"), { target: { value: "from" } });
    fireEvent.change(screen.getByLabelText("Operator syarat 1"), { target: { value: "is" } });
    fireEvent.change(screen.getByLabelText("Nilai syarat 1"), { target: { value: "bos@x.test" } });
    fireEvent.click(screen.getByText("Tambah tindakan"));
    fireEvent.change(screen.getByLabelText("Jenis tindakan 1"), { target: { value: "moveTo" } });
    fireEvent.change(screen.getByLabelText("Folder tindakan 1"), { target: { value: "Kerja" } });
    fireEvent.click(screen.getByLabelText("Berhenti memproses aturan lain"));
    fireEvent.click(screen.getByRole("button", { name: "Simpan aturan" }));
    expect(onSave).toHaveBeenCalledTimes(1);
    const hasil = onSave.mock.calls[0][0] as Rule;
    expect(hasil.name).toBe("Dari bos");
    expect(hasil.conditions).toEqual([{ field: "from", op: "is", value: "bos@x.test" }]);
    expect(hasil.actions).toEqual([{ kind: "moveTo", folder: "Kerja" }]);
    expect(hasil.stop).toBe(true);
  });

  it("menolak syarat kosong", () => {
    const onSave = setup();
    fireEvent.change(screen.getByLabelText("Nama aturan"), { target: { value: "X" } });
    fireEvent.click(screen.getByText("Tambah syarat"));
    fireEvent.click(screen.getByText("Tambah tindakan"));
    fireEvent.change(screen.getByLabelText("Folder tindakan 1"), { target: { value: "Kerja" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan aturan" }));
    expect(screen.getByRole("alert").textContent).toBe("Semua syarat harus diisi");
    expect(onSave).not.toHaveBeenCalled();
  });
});
