import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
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
});
