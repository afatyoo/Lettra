import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { Backend } from "../data/backend";
import { drag, fit } from "./movableDialog";
import { SettingsDialog } from "./SettingsDialog";

const box = { x: 200, y: 100, w: 720, h: 580 };

describe("letak dan ukuran dialog", () => {
  it("bergeser, tetapi tetap utuh di dalam jendela", () => {
    expect(drag(box, "move", 50, -20, 1280, 800)).toEqual({ ...box, x: 250, y: 80 });
    expect(drag(box, "move", 5000, 5000, 1280, 800)).toEqual({ ...box, x: 552, y: 212 });
    expect(drag(box, "move", -5000, -5000, 1280, 800)).toEqual({ ...box, x: 8, y: 8 });
  });

  it("menarik satu sisi tidak memindahkan sisi seberangnya", () => {
    expect(drag(box, "se", 100, 50, 1280, 800)).toEqual({ x: 200, y: 100, w: 820, h: 630 });
    expect(drag(box, "nw", 60, 30, 1280, 800)).toEqual({ x: 260, y: 130, w: 660, h: 550 });
    // Batas terkecil: sisi kanan dan bawah tetap di 920 dan 680.
    expect(drag(box, "nw", 900, 900, 1280, 800)).toEqual({ x: 360, y: 320, w: 560, h: 360 });
    expect(drag(box, "e", 5000, 0, 1280, 800)).toEqual({ ...box, w: 1072 });
  });

  it("mengecil kalau jendela aplikasi lebih kecil dari ukuran tersimpan", () => {
    expect(fit({ x: 900, y: 700, w: 1100, h: 900 }, 900, 560)).toEqual({ x: 8, y: 8, w: 884, h: 544 });
  });
});

describe("jendela Pengaturan", () => {
  beforeEach(() => localStorage.removeItem("lettra.settingsBox"));

  function open() {
    const onClose = vi.fn();
    const backend = { account: "budi@contoh.test", server: "", live: true, version: vi.fn(async () => "0.1.0") } as unknown as Backend;
    const view = render(<SettingsDialog backend={backend} signature="" onSignatureSaved={vi.fn()} onAccount={vi.fn()} onClose={onClose} />);
    const dialog = screen.getByRole("dialog");
    vi.spyOn(dialog, "getBoundingClientRect").mockReturnValue({ left: 100, top: 60, width: 720, height: 580, right: 820, bottom: 640, x: 100, y: 60, toJSON: () => ({}) });
    return { ...view, dialog, onClose };
  }

  it("digeser lewat judulnya, diingat, dan kembali ke tengah dengan klik dua kali", () => {
    const { dialog, unmount } = open();
    const title = screen.getByRole("heading", { name: "Pengaturan" });
    fireEvent.pointerDown(title, { button: 0, pointerId: 1, clientX: 150, clientY: 80 });
    fireEvent.pointerMove(window, { pointerId: 1, clientX: 190, clientY: 100 });
    fireEvent.pointerUp(window, { pointerId: 1 });
    expect(dialog.style.left).toBe("140px");
    expect(document.body.classList.contains("resizing")).toBe(false);
    unmount();
    const again = open();
    expect(again.dialog.style.left).toBe("140px");
    fireEvent.doubleClick(screen.getByRole("heading", { name: "Pengaturan" }), { clientX: 150, clientY: 80 });
    expect(again.dialog.style.left).toBe("");
    expect(localStorage.getItem("lettra.settingsBox")).toBeNull();
  });

  it("tarikan ukuran yang dilepas di luar tidak menutup dialog", () => {
    const { dialog, onClose, container } = open();
    fireEvent.pointerDown(container.querySelector(".dialog-edge.e")!, { button: 0, pointerId: 1, clientX: 820, clientY: 300 });
    fireEvent.pointerMove(window, { pointerId: 1, clientX: 900, clientY: 300 });
    fireEvent.pointerUp(window, { pointerId: 1 });
    fireEvent.click(screen.getByTestId("settings-overlay"));
    expect(dialog.style.width).toBe("800px");
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.pointerDown(screen.getByTestId("settings-overlay"), { button: 0 });
    fireEvent.click(screen.getByTestId("settings-overlay"));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("menekan tombol di bagian atas tidak menggeser dialog", () => {
    const { dialog } = open();
    fireEvent.pointerDown(screen.getByRole("button", { name: "Tutup" }), { button: 0, pointerId: 1, clientX: 800, clientY: 80 });
    fireEvent.pointerMove(window, { pointerId: 1, clientX: 700, clientY: 200 });
    expect(dialog.style.left).toBe("");
  });
});
