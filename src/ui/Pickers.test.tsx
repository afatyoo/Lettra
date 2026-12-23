import { useState } from "react";
import { expect, it, vi } from "vitest";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { Pickers } from "./Pickers";

function Form({ onChange }: { onChange: (v: string) => void }) {
  const [v, setV] = useState("a");
  const [d, setD] = useState("2026-12-24");
  return (
    <>
      <select aria-label="Warna" value={v} onChange={(e) => { setV(e.target.value); onChange(e.target.value); }}>
        <option value="a">Merah</option><option value="b" disabled>Kuning</option><option value="c">Biru</option>
      </select>
      <input aria-label="Tenggat" type="date" value={d} onChange={(e) => { setD(e.target.value); onChange(e.target.value); }} />
      <Pickers />
    </>
  );
}

it("dropdown: dipilih dengan klik, React menerima nilainya", () => {
  const onChange = vi.fn();
  render(<Form onChange={onChange} />);
  const el = screen.getByLabelText("Warna", { selector: "select" });
  expect(fireEvent.mouseDown(el)).toBe(false);
  fireEvent.click(within(screen.getByRole("listbox")).getByRole("option", { name: "Biru" }));
  expect(onChange).toHaveBeenCalledWith("c");
  expect((el as HTMLSelectElement).value).toBe("c");
  expect(document.querySelector(".picker")).toBeNull();
});

it("dropdown: keyboard melewati pilihan nonaktif, Esc hanya menutup dropdown", () => {
  const onChange = vi.fn();
  const outer = vi.fn();
  window.addEventListener("keydown", outer);
  render(<Form onChange={onChange} />);
  const el = screen.getByLabelText("Warna", { selector: "select" });
  fireEvent.keyDown(el, { key: "ArrowDown" });
  fireEvent.keyDown(screen.getByRole("listbox"), { key: "Escape" });
  expect(document.querySelector(".picker")).toBeNull();
  expect(outer).not.toHaveBeenCalled();
  fireEvent.keyDown(el, { key: "ArrowDown" });
  fireEvent.keyDown(screen.getByRole("listbox"), { key: "ArrowDown" });
  fireEvent.keyDown(screen.getByRole("listbox"), { key: "Enter" });
  expect(onChange).toHaveBeenCalledWith("c");
  window.removeEventListener("keydown", outer);
});

it("tanggal: dipilih dari kalender dan bisa dikosongkan", () => {
  const onChange = vi.fn();
  render(<Form onChange={onChange} />);
  const el = screen.getByLabelText("Tenggat");
  fireEvent.click(el, { detail: 1 });
  fireEvent.click(document.getElementById("picker-day-2026-12-31")!);
  expect(onChange).toHaveBeenLastCalledWith("2026-12-31");
  fireEvent.click(el, { detail: 1 });
  fireEvent.click(screen.getByRole("button", { name: "Hapus tanggal" }));
  expect(onChange).toHaveBeenLastCalledWith("");
});
