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

describe("Composer, tanda tangan berformat", () => {
  const logo = "data:image/png;base64,iVBORw0KGgo=";
  const library = {
    list: [
      { id: "s1", name: "Kantor", text: "Uji", html: `<b>Uji</b><br><img data-cid="sig-logo" src="${logo}">` },
      { id: "s2", name: "Tim", text: "Tim Aktiva" },
    ],
    newId: "s1", replyId: "s1", byIdentity: { b: { newId: "s2", replyId: "s2" } },
  };
  it("mengganti tanda tangan sesuai identitas pengirim", async () => {
    const draft = { ...emptyDraft, html: `<p><br></p><div data-signature>--<br>${library.list[0].html}</div>` };
    render(<Composer draft={draft} backend={backendTiruan()} addresses={[]} onClose={() => {}} library={library} />);
    const pilih = await screen.findByLabelText("Dari");
    fireEvent.change(pilih, { target: { value: "b" } });
    await waitFor(() => expect(document.querySelector("[data-signature]")!.textContent).toContain("Tim Aktiva"));
  });
  it("logo tanda tangan ikut terkirim sebagai lampiran inline", async () => {
    localStorage.clear();
    const backend = backendTiruan();
    const draft = { ...emptyDraft, to: "budi@contoh.test", subject: "Halo", html: `<p>Isi</p><div data-signature>--<br>${library.list[0].html}</div>` };
    render(<Composer draft={draft} backend={backend} addresses={[]} onClose={() => {}} library={library} />);
    fireEvent.click(await screen.findByRole("button", { name: /Kirim/ }));
    await waitFor(() => expect(backend.send).toHaveBeenCalled());
    const out = (backend.send as ReturnType<typeof vi.fn>).mock.calls[0][0];
    expect(out.html).toContain('src="cid:sig-logo"');
    expect(out.attachments).toEqual([expect.objectContaining({ cid: "sig-logo", mime: "image/png", data: "iVBORw0KGgo=" })]);
  });
});
