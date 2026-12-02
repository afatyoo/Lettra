import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, Identity } from "../data/backend";
import { Composer, emptyDraft } from "./Composer";

const identitas: Identity[] = [
  { id: "a", name: "Uji", email: "uji@lettra.test", replyTo: "", textSignature: "Salam" },
  { id: "b", name: "Tim", email: "tim@lettra.test", replyTo: "", textSignature: '<img src=x onerror="window.__xss=1"><b>tebal</b>' },
];

function backendTiruan(): Backend {
  return {
    account: "uji@lettra.test",
    identities: vi.fn(async () => identitas),
    settings: vi.fn(async () => ({})),
    saveDraft: vi.fn(async () => "d1"),
    discardDraft: vi.fn(async () => {}),
    send: vi.fn(async () => {}),
  } as unknown as Backend;
}

describe("Composer, tanda tangan identitas", () => {
  it("tanda tangan dari server ditampilkan sebagai teks, bukan HTML", async () => {
    render(<Composer draft={emptyDraft} backend={backendTiruan()} addresses={[]} onClose={() => {}} />);
    const pilih = await screen.findByLabelText("Dari");
    fireEvent.change(pilih, { target: { value: "b" } });
    await waitFor(() => expect(document.querySelector("[data-signature]")).not.toBeNull());
    const blok = document.querySelector("[data-signature]") as HTMLElement;
    expect(blok.querySelector("img")).toBeNull();
    expect(blok.querySelector("b")).toBeNull();
    expect(blok.textContent).toContain('<img src=x onerror="window.__xss=1"><b>tebal</b>');
    expect((window as unknown as { __xss?: number }).__xss).toBeUndefined();
  });

  it("tanda tangan biasa dengan baris baru tetap rapi", async () => {
    const b = backendTiruan();
    (b.identities as ReturnType<typeof vi.fn>).mockResolvedValue([
      { ...identitas[0] },
      { ...identitas[1], textSignature: "Budi\nKantor" },
    ]);
    render(<Composer draft={emptyDraft} backend={b} addresses={[]} onClose={() => {}} />);
    fireEvent.change(await screen.findByLabelText("Dari"), { target: { value: "b" } });
    await waitFor(() => expect(document.querySelector("[data-signature]")).not.toBeNull());
    expect(document.querySelector("[data-signature]")!.innerHTML).toContain("Budi<br>Kantor");
  });
});
