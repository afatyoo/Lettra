import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, Identity } from "../data/backend";
import { Composer, emptyDraft } from "./Composer";

const identitas: Identity[] = [
  { id: "a", name: "Uji", email: "uji@lettra.test", textSignature: "Salam" },
  { id: "b", name: "Tim", email: "tim@lettra.test", textSignature: '<img src=x onerror="window.__xss=1"><b>tebal</b>' },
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

describe("Composer, sebelum kirim", () => {
  const kirim = () => fireEvent.click(screen.getByRole("button", { name: "Kirim" }));
  const buka = (b: Backend, isi = {}) => render(<Composer draft={{ ...emptyDraft, to: "budi@contoh.test", ...isi }} backend={b} addresses={[]} onClose={() => {}} />);

  it("subjek kosong ditanya dulu, dan bisa tetap dikirim", async () => {
    const b = backendTiruan();
    buka(b);
    kirim();
    expect((await screen.findByRole("alert")).textContent).toContain("Subjeknya masih kosong.");
    expect(b.send).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Kirim tanpa subjek" }));
    await waitFor(() => expect(b.send).toHaveBeenCalledTimes(1));
  });

  it("pertanyaannya hilang begitu subjek diisi", async () => {
    const b = backendTiruan();
    buka(b);
    kirim();
    await screen.findByRole("alert");
    fireEvent.change(screen.getByLabelText("Subjek"), { target: { value: "Halo" } });
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    kirim();
    await waitFor(() => expect(b.send).toHaveBeenCalledTimes(1));
  });

  it("berkas yang dijatuhkan jadi lampiran", async () => {
    const b = backendTiruan();
    buka(b, { subject: "Halo" });
    const jendela = screen.getByRole("dialog", { name: "Email baru" });
    const dataTransfer = { types: ["Files"], files: [new File(["isi"], "laporan.txt", { type: "text/plain" })] };
    fireEvent.dragOver(jendela, { dataTransfer });
    expect(screen.getByText("Lepas untuk melampirkan")).toBeTruthy();
    fireEvent.drop(jendela, { dataTransfer });
    await screen.findByText(/laporan\.txt/);
    expect(screen.queryByText("Lepas untuk melampirkan")).toBeNull();
    kirim();
    await waitFor(() => expect(b.send).toHaveBeenCalledTimes(1));
    expect((b.send as ReturnType<typeof vi.fn>).mock.calls[0][0].attachments).toEqual([{ name: "laporan.txt", mime: "text/plain", data: "aXNp" }]);
  });
});

describe("Composer, tautan, Balas ke, dan letak tanda tangan", () => {
  const isi = () => screen.getByRole("textbox", { name: "Isi email" });
  it("alamat tanpa https dilengkapi, yang salah diberi tahu", async () => {
    const exec = vi.fn();
    Object.defineProperty(document, "execCommand", { value: exec, configurable: true });
    render(<Composer draft={{ ...emptyDraft, html: "<p>halo</p>" }} backend={backendTiruan()} addresses={[]} onClose={() => {}} />);
    const r = document.createRange();
    r.selectNodeContents(isi());
    window.getSelection()!.removeAllRanges();
    window.getSelection()!.addRange(r);
    fireEvent.click(screen.getByRole("button", { name: "Tautan" }));
    fireEvent.change(screen.getByLabelText("Alamat tautan"), { target: { value: "javascript:alert(1)" } });
    fireEvent.click(screen.getByRole("button", { name: "Sisipkan" }));
    expect(screen.getByRole("alert").textContent).toBe("Alamat tautan ini belum benar.");
    expect(exec).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("Alamat tautan"), { target: { value: "contoh.com" } });
    fireEvent.click(screen.getByRole("button", { name: "Sisipkan" }));
    expect(exec).toHaveBeenCalledWith("createLink", false, "https://contoh.com");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("Balas ke yang salah ditahan sebelum masuk Kotak Keluar", async () => {
    const b = backendTiruan();
    render(<Composer draft={{ ...emptyDraft, to: "b@x.test", subject: "S", replyTo: "balas" }} backend={b} addresses={[]} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Kirim" }));
    expect((await screen.findByRole("alert")).textContent).toContain("balas");
    expect(b.send).not.toHaveBeenCalled();
  });

  it("balasan memakai identitas dan tanda tangan draft, di atas kutipan, lalu ikut terkirim", async () => {
    const b = backendTiruan();
    const lib = { list: [{ id: "s2", name: "Tim", text: "Tim Aktiva" }], newId: null, replyId: null, byIdentity: { b: { newId: "s2", replyId: "s2" } } };
    render(<Composer library={lib} backend={b} addresses={[]} onClose={() => {}}
      draft={{ ...emptyDraft, to: "b@x.test", subject: "Re: S", inReplyTo: "m", identityId: "b", html: "<p><br></p><p data-quote>Pada x, y menulis:</p><blockquote>lama</blockquote>" }} />);
    await waitFor(() => expect(isi().textContent).toContain("Tim Aktiva"));
    expect(isi().innerHTML.indexOf("Tim Aktiva")).toBeLessThan(isi().innerHTML.indexOf("data-quote"));
    expect((screen.getByLabelText("Dari") as HTMLSelectElement).value).toBe("b");
    fireEvent.click(screen.getByRole("button", { name: "Kirim" }));
    await waitFor(() => expect(b.send).toHaveBeenCalled());
    expect((b.send as ReturnType<typeof vi.fn>).mock.calls[0][0].identityId).toBe("b");
  });
});

describe("Composer, sebelum kirim", () => {
  it("menunggu berkas yang masih dibaca, supaya lampirannya ikut", async () => {
    const b = backendTiruan();
    const readers: FileReader[] = [];
    const baca = vi.spyOn(FileReader.prototype, "readAsDataURL").mockImplementation(function (this: FileReader) { readers.push(this); });
    try {
      render(<Composer draft={{ ...emptyDraft, to: "budi@contoh.test", subject: "Laporan" }} backend={b} addresses={[]} onClose={() => {}} />);
      await screen.findByLabelText("Dari");
      fireEvent.change(document.querySelector("input[type=file]")!, { target: { files: [new File(["isi"], "laporan.txt", { type: "text/plain" })] } });
      fireEvent.click(screen.getByRole("button", { name: /^Kirim/ }));
      fireEvent.keyDown(screen.getByRole("dialog"), { key: "Enter", ctrlKey: true });
      expect(b.send).not.toHaveBeenCalled();
      Object.defineProperty(readers[0], "result", { value: "data:text/plain;base64,aXNp" });
      readers[0].onload!({} as ProgressEvent<FileReader>);
      await screen.findByText("laporan.txt");
      fireEvent.click(screen.getByRole("button", { name: /^Kirim/ }));
      await waitFor(() => expect(b.send).toHaveBeenCalledTimes(1));
      expect((b.send as ReturnType<typeof vi.fn>).mock.calls[0][0].attachments).toHaveLength(1);
    } finally { baca.mockRestore(); }
  });

  it("identitas yang sudah dihapus diganti dengan yang terlihat di layar", async () => {
    const b = backendTiruan();
    render(<Composer draft={{ ...emptyDraft, to: "budi@contoh.test", subject: "Halo", identityId: "sudah-dihapus" }} backend={b} addresses={[]} onClose={() => {}} />);
    const from = await screen.findByLabelText("Dari") as HTMLSelectElement;
    fireEvent.click(screen.getByRole("button", { name: /^Kirim/ }));
    await waitFor(() => expect(b.send).toHaveBeenCalled());
    expect((b.send as ReturnType<typeof vi.fn>).mock.calls[0][0].identityId).toBe(from.value);
  });
});
