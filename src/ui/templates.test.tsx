import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { demoBackend } from "../data/backend";
import { Composer, emptyDraft } from "./Composer";
import { SettingsDialog } from "./SettingsDialog";
import { insertTemplate, parseTemplates, saveTemplates, templateBody, TEMPLATES_KEY } from "./templates";

const TTD = "<p><br></p><div data-signature>--<br>Uji</div>";
const KUTIPAN = "<p><br></p><p data-quote>Pada Senin, Budi menulis:</p><blockquote>Isi lama</blockquote>";
function editor(html: string) {
  const el = document.createElement("div");
  el.innerHTML = html;
  document.body.append(el);
  return el;
}
const isi = async (b: ReturnType<typeof demoBackend>) => parseTemplates(await b.settings());

beforeEach(() => { localStorage.clear(); document.body.innerHTML = ""; });

describe("isi template", () => {
  it("tanda tangan dan kutipan tidak ikut tersimpan", () => {
    expect(templateBody(editor(`<p>Terima <b>kasih</b></p>${TTD}${KUTIPAN}`))).toBe("<p>Terima <b>kasih</b></p>");
    expect(templateBody(editor(`<p>Halo</p><p>Pada Senin, Budi menulis:</p><blockquote>x</blockquote>`))).toBe("<p>Halo</p>");
    expect(templateBody(editor(`${TTD}${KUTIPAN}`))).toBe("");
  });

  it("tulisan di bawah kutipan tetap ikut", () => {
    expect(templateBody(editor(`${KUTIPAN}<p>Jawaban bawah</p>`))).toBe("<p>Jawaban bawah</p>");
  });

  it("disisipkan di kursor", () => {
    const el = editor(`<p>awal akhir</p>${TTD}`);
    const r = document.createRange();
    r.setStart(el.querySelector("p")!.firstChild!, 5);
    insertTemplate(el, "<b>T</b>", r);
    expect(el.querySelector("p")!.innerHTML).toBe("awal <b>T</b>akhir");
  });

  it("tanpa kursor, atau kursor di kutipan, masuk di atas tanda tangan dan kutipan", () => {
    for (const pakaiKursor of [false, true]) {
      const el = editor(`${TTD}${KUTIPAN}`);
      const r = document.createRange();
      r.setStart(el.querySelector("blockquote")!.firstChild!, 2);
      insertTemplate(el, "<p>T</p>", pakaiKursor ? r : null);
      expect(el.innerHTML).toBe(editor(`<p>T</p>${TTD}${KUTIPAN}`).innerHTML);
    }
    const terisi = editor(`<p>Halo</p>${KUTIPAN}`);
    insertTemplate(terisi, "<p>T</p>", null);
    expect(terisi.textContent).toMatch(/^HaloTPada/);
  });

  it("HTML berbahaya dibuang saat dibaca, disimpan, dan disisipkan", async () => {
    const jahat = '<p onclick="x()">A<script>alert(1)</script><a href="javascript:x()">b</a></p>';
    expect(parseTemplates({ [TEMPLATES_KEY]: JSON.stringify([{ id: "1", name: "J", html: jahat }]) })[0].html).toBe("<p>A<a>b</a></p>");
    const b = demoBackend();
    await saveTemplates(b, [{ id: "1", name: "J", html: jahat }]);
    expect((await b.settings())[TEMPLATES_KEY]).not.toMatch(/script|onclick/);
    const el = editor("");
    insertTemplate(el, jahat, null);
    expect(el.innerHTML).toBe("<p>A<a>b</a></p>");
  });

  it("gambar yang disisipkan dua kali punya Content-ID berbeda", () => {
    const el = editor("");
    const img = '<img data-cid="a" src="data:image/png;base64,iVBO">';
    insertTemplate(el, img, null); insertTemplate(el, img, null);
    const ids = [...el.querySelectorAll("img")].map((x) => x.getAttribute("data-cid"));
    expect(new Set(ids).size).toBe(2);
  });

  it("nama kosong, nama kembar, dan ukuran berlebih ditolak", async () => {
    const b = demoBackend();
    await expect(saveTemplates(b, [{ id: "1", name: " ", html: "x" }])).rejects.toMatch(/Beri nama/);
    await expect(saveTemplates(b, [{ id: "1", name: "A", html: "x" }, { id: "2", name: "a", html: "y" }])).rejects.toMatch(/sudah dipakai/);
    await expect(saveTemplates(b, [{ id: "1", name: "A", html: "x".repeat(1_000_001) }])).rejects.toMatch(/terlalu besar/);
    expect(await isi(b)).toEqual([]);
  });
});

describe("template di jendela tulis", () => {
  it("simpan tulisan sekarang, lalu sisipkan di email lain", async () => {
    const b = demoBackend();
    const { unmount } = render(<Composer draft={{ ...emptyDraft, html: `<p>Terima kasih</p>${TTD}` }} backend={b} addresses={[]} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Template" }));
    fireEvent.click(await screen.findByRole("button", { name: "Simpan tulisan ini sebagai template" }));
    fireEvent.change(screen.getByLabelText("Nama template"), { target: { value: "Makasih" } });
    fireEvent.click(screen.getByRole("button", { name: "Simpan" }));
    await screen.findByText("Template Makasih disimpan.");
    expect(await isi(b)).toMatchObject([{ name: "Makasih", html: "<p>Terima kasih</p>" }]);
    unmount();

    render(<Composer draft={{ ...emptyDraft, html: `${TTD}${KUTIPAN}` }} backend={b} addresses={[]} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Template" }));
    fireEvent.click(await screen.findByRole("button", { name: "Sisipkan template Makasih" }));
    expect(document.querySelector(".editor")!.textContent).toMatch(/^Terima kasih--Uji/);
    // Hasil sisipan langsung ikut tersimpan sebagai draft.
    expect(Object.keys(localStorage).some((k) => k.startsWith("lettra.drafts.") && localStorage.getItem(k)!.includes("Terima kasih"))).toBe(true);
  });
});

describe("template di Pengaturan", () => {
  it("buat, ganti nama, ubah isi, dan hapus", async () => {
    const b = demoBackend();
    await saveTemplates(b, [{ id: "a", name: "Lama", html: "<p>Satu</p>" }]);
    render(<SettingsDialog backend={b} signature="" onSignatureSaved={() => {}} onAccount={() => {}} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("tab", { name: "Template" }));
    const panel = await screen.findByRole("tabpanel", { name: "Template" });
    fireEvent.change(await within(panel).findByLabelText("Nama"), { target: { value: "Baru namanya" } });
    const box = within(panel).getByRole("textbox", { name: "Isi template" });
    expect(box.innerHTML).toBe("<p>Satu</p>");
    box.innerHTML = "<p>Dua</p>";
    Object.defineProperty(box, "innerText", { value: "Dua" }); // jsdom tidak punya innerText
    fireEvent.input(box);
    fireEvent.click(within(panel).getByRole("button", { name: "Simpan" }));
    await within(panel).findByText("Tersimpan");
    expect(await isi(b)).toEqual([{ id: "a", name: "Baru namanya", html: "<p>Dua</p>" }]);
    fireEvent.click(within(panel).getByRole("button", { name: /Baru$/ }));
    fireEvent.click(within(panel).getByRole("button", { name: "Simpan" }));
    await waitFor(async () => expect((await isi(b)).map((x) => x.name)).toEqual(["Baru namanya", "Template 2"]));
    fireEvent.click(within(panel).getByRole("option", { name: "Baru namanya" }));
    fireEvent.click(within(panel).getByRole("button", { name: /Hapus$/ }));
    fireEvent.click(within(panel).getByRole("button", { name: "Ya, hapus" }));
    await waitFor(async () => expect((await isi(b)).map((x) => x.name)).toEqual(["Template 2"]));
  });

  it("gagal membaca setelan: tombol simpan mati, template lama tidak terhapus", async () => {
    const b = demoBackend();
    b.settings = vi.fn(async () => { throw "Akun tidak ditemukan"; });
    b.setSetting = vi.fn(async () => {});
    render(<SettingsDialog backend={b} signature="" onSignatureSaved={() => {}} onAccount={() => {}} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("tab", { name: "Template" }));
    const panel = await screen.findByRole("tabpanel", { name: "Template" });
    await within(panel).findByText("Akun tidak ditemukan");
    expect((within(panel).getByRole("button", { name: "Simpan" }) as HTMLButtonElement).disabled).toBe(true);
    expect(b.setSetting).not.toHaveBeenCalled();
  });
});

describe("template yang belum disimpan", () => {
  it("tetap ada setelah pindah bagian, dan hapus bisa dibatalkan", async () => {
    const b = demoBackend();
    await saveTemplates(b, [{ id: "a", name: "Lama", html: "<p>Satu</p>" }]);
    render(<SettingsDialog backend={b} signature="" onSignatureSaved={() => {}} onAccount={() => {}} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("tab", { name: "Template" }));
    fireEvent.change(await screen.findByLabelText("Nama"), { target: { value: "Belum disimpan" } });
    fireEvent.click(screen.getByRole("tab", { name: "Umum" }));
    expect(screen.queryByRole("tabpanel", { name: "Template" })).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "Template" }));
    expect((screen.getByLabelText("Nama") as HTMLInputElement).value).toBe("Belum disimpan");
    fireEvent.click(screen.getByRole("button", { name: /Hapus$/ }));
    fireEvent.click(screen.getByRole("button", { name: "Batal" }));
    expect((await isi(b)).map((x) => x.name)).toEqual(["Lama"]);
  });
});
