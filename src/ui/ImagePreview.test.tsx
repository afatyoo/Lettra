import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ImagePreview } from "./ImagePreview";

describe("ImagePreview", () => {
  it("menampilkan gambar", () => {
    render(<ImagePreview preview={{ kind: "image", mime: "image/png", data: "data:image/png;base64,AAAA" }} name="logo.png" onDownload={() => {}} onClose={() => {}} />);
    const img = screen.getByRole("img", { name: "logo.png" });
    expect(img.getAttribute("src")).toContain("data:image/png");
  });

  it("menampilkan teks apa adanya, bukan HTML", () => {
    render(<ImagePreview preview={{ kind: "text", mime: "text/plain", data: "<b>halo</b>" }} name="catatan.txt" onDownload={() => {}} onClose={() => {}} />);
    expect(screen.getByText("<b>halo</b>").tagName).toBe("PRE");
  });

  it("Esc menutup dialog", () => {
    const onClose = vi.fn();
    render(<ImagePreview preview={{ kind: "none", mime: "application/pdf", data: "" }} name="a.pdf" onDownload={() => {}} onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });

  it("tombol Unduh memanggil aksi", () => {
    const onDownload = vi.fn();
    render(<ImagePreview preview={{ kind: "none", mime: "application/pdf", data: "" }} name="a.pdf" onDownload={onDownload} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Unduh" }));
    expect(onDownload).toHaveBeenCalled();
  });
});
