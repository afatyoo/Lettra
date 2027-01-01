import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { ContextMenu } from "./ContextMenu";

function setup() {
  const onBalas = vi.fn();
  const onHapus = vi.fn();
  const onClose = vi.fn();
  render(
    <ContextMenu x={10} y={10} onClose={onClose} items={[
      { id: "balas", label: "Balas", onSelect: onBalas },
      { id: "sep", separator: true },
      { id: "hapus", label: "Hapus", onSelect: onHapus },
    ]} />,
  );
  return { onBalas, onHapus, onClose };
}

describe("ContextMenu", () => {
  it("menampilkan item sebagai menuitem", () => {
    setup();
    expect(screen.getByRole("menu")).toBeTruthy();
    expect(screen.getAllByRole("menuitem").map((b) => b.textContent)).toEqual(["Balas", "Hapus"]);
    expect(screen.getByRole("separator")).toBeTruthy();
  });

  it("klik item memanggil aksi lalu menutup", () => {
    const { onBalas, onClose } = setup();
    fireEvent.click(screen.getByText("Balas"));
    expect(onBalas).toHaveBeenCalled();
    expect(onClose).toHaveBeenCalled();
  });

  it("panah bawah memindah fokus dan Enter menjalankan", () => {
    const { onHapus } = setup();
    const menu = screen.getByRole("menu");
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    fireEvent.keyDown(menu, { key: "Enter" });
    expect(onHapus).toHaveBeenCalled();
  });

  it("Esc menutup menu", () => {
    const { onClose } = setup();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });

  it("fokus sungguhan ikut item yang disorot, dan menggulir isi menu tidak menutupnya", () => {
    const { onClose } = setup();
    const menu = screen.getByRole("menu");
    expect(document.activeElement).toBe(screen.getByText("Balas"));
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(screen.getByText("Hapus"));
    fireEvent.scroll(menu);
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.scroll(window);
    expect(onClose).toHaveBeenCalled();
  });

  it("Tab ke item lain lalu Enter menjalankan item itu", () => {
    const { onBalas, onHapus } = setup();
    act(() => screen.getByText("Hapus").focus());
    fireEvent.keyDown(screen.getByText("Hapus"), { key: "Enter" });
    expect(onHapus).toHaveBeenCalled();
    expect(onBalas).not.toHaveBeenCalled();
  });

  it("setelah ditutup, fokus kembali ke tempat semula", () => {
    const row = document.createElement("button");
    document.body.append(row);
    row.focus();
    const { unmount } = render(<ContextMenu x={1} y={1} onClose={() => {}} items={[{ id: "a", label: "A" }]} />);
    expect(document.activeElement).not.toBe(row);
    unmount();
    expect(document.activeElement).toBe(row);
    row.remove();
  });
});
