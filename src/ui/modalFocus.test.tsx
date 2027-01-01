import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { AdvancedSearch } from "./AdvancedSearch";
import { ConfirmDialog } from "./ConfirmDialog";
import { watchModals } from "./modalFocus";

function Layar() {
  const [cari, setCari] = useState(false);
  const [tanya, setTanya] = useState(false);
  return (
    <>
      <button onClick={() => setCari(true)}>Buka</button>
      <button>Lain</button>
      {cari && <AdvancedSearch initial={{ text: "" }} folders={[]} labels={[]} onApply={() => setTanya(true)} onClose={() => setCari(false)} />}
      {tanya && <ConfirmDialog title="Yakin?" text="" action="Ya" run={() => {}} onClose={() => setTanya(false)} />}
    </>
  );
}

describe("fokus dialog modal", () => {
  let stop = () => {};
  beforeEach(() => { stop = watchModals(); });
  afterEach(() => stop());
  const buka = async () => {
    render(<Layar />);
    act(() => screen.getByText("Buka").focus());
    fireEvent.click(screen.getByText("Buka"));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Dari")));
  };

  it("dialog yang terbuka mendapat fokus, dan fokus kembali setelah ditutup", async () => {
    await buka();
    fireEvent.click(screen.getByRole("button", { name: "Batal" }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByText("Buka")));
  });

  it("Tab tidak keluar dari dialog, ke dua arah", async () => {
    await buka();
    fireEvent.keyDown(document.activeElement!, { key: "Tab", shiftKey: true });
    act(() => screen.getByText("Lain").focus());
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Batal" }));
    fireEvent.keyDown(document.activeElement!, { key: "Tab" });
    act(() => screen.getByText("Buka").focus());
    expect(document.activeElement).toBe(screen.getByLabelText("Dari"));
  });

  it("dialog di atas dialog: fokus kembali ke dialog di bawahnya", async () => {
    await buka();
    const terapkan = screen.getByRole("button", { name: "Terapkan" });
    act(() => terapkan.focus());
    fireEvent.click(terapkan);
    const ya = await screen.findByRole("button", { name: "Ya" });
    expect(ya.closest("[aria-modal]")!.contains(document.activeElement)).toBe(true);
    fireEvent.click(ya);
    await waitFor(() => expect(document.activeElement).toBe(terapkan));
  });
});
