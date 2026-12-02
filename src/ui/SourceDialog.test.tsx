import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { SourceDialog } from "./SourceDialog";

describe("SourceDialog", () => {
  it("menampilkan tabel header dan isi", () => {
    render(<SourceDialog source={{ headers: [{ name: "Subject", value: "Rapat" }], text: "Isi mentah", truncated: false }} onClose={() => {}} />);
    expect(screen.getByText("Subject")).toBeTruthy();
    expect(screen.getByText("Rapat")).toBeTruthy();
    expect(screen.getByText("Isi mentah")).toBeTruthy();
    expect(screen.queryByText(/dipotong/)).toBeNull();
  });

  it("memberi catatan saat isi dipotong", () => {
    render(<SourceDialog source={{ headers: [], text: "x", truncated: true }} onClose={() => {}} />);
    expect(screen.getByText(/dipotong sampai/)).toBeTruthy();
  });

  it("Esc menutup", () => {
    const onClose = vi.fn();
    render(<SourceDialog source={{ headers: [], text: "", truncated: false }} onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });
});
