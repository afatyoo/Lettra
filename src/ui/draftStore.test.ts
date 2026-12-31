import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../data/backend";
import { dropDraft, listDrafts, loadDraft, pushDraft, saveDraft, serverIdOf } from "./draftStore";

const A = "uji@lettra.test";
const kosong = { to: "", cc: "", subject: "", html: "", inReplyTo: null };
const isi = { to: "", cc: "", bcc: "", subject: "", html: "", text: "", attachments: [] };
const berkas = (n: number) => ({ name: "besar.pdf", mime: "application/pdf", data: "A".repeat(n) });

function server(ids: string[]) {
  return { account: A, saveDraft: vi.fn(async () => ids.shift()!), discardDraft: vi.fn(async () => {}) } as unknown as Backend & { saveDraft: ReturnType<typeof vi.fn>; discardDraft: ReturnType<typeof vi.fn> };
}
/** localStorage yang hanya muat `max` karakter. */
function penuh(max: number) {
  const asli = Storage.prototype.setItem;
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (this: Storage, k: string, v: string) {
    let total = k.length + v.length;
    for (let i = 0; i < this.length; i += 1) { const key = this.key(i)!; if (key !== k) total += key.length + this.getItem(key)!.length; }
    if (total > max) throw new DOMException("penuh", "QuotaExceededError");
    asli.call(this, k, v);
  });
}

beforeEach(() => localStorage.clear());
afterEach(() => { vi.restoreAllMocks(); listDrafts([A]).forEach((d) => dropDraft(server([]), d.id)); });

describe("draft lokal", () => {
  it("tiap draft punya tempat sendiri, dan membuang satu tidak menyentuh yang lain", () => {
    saveDraft(A, "1", { ...kosong, subject: "Satu", html: "<p>a\nb</p>", replyTo: "r@x.test" });
    saveDraft(A, "2", { ...kosong, subject: "Dua", files: [berkas(10)] });
    expect(listDrafts([A]).map((d) => d.subject).sort()).toEqual(["Dua", "Satu"]);
    expect(loadDraft(A, "1")).toMatchObject({ subject: "Satu", html: "<p>a\nb</p>", replyTo: "r@x.test", saved: true });
    dropDraft(server([]), "1");
    expect(loadDraft(A, "1")).toBeNull();
    expect(loadDraft(A, "2")!.files).toEqual([berkas(10)]);
  });

  it("draft hanya muncul di akun pengirimnya", () => {
    saveDraft("kerja@contoh.test", "k", { ...kosong, subject: "Kerja" });
    expect(listDrafts([A])).toEqual([]);
    expect(listDrafts([A, "kerja@contoh.test"])).toMatchObject([{ account: "kerja@contoh.test", subject: "Kerja" }]);
  });

  it("draft format lama dipindah beserta id servernya", () => {
    localStorage.setItem(`lettra.draft.${A}`, JSON.stringify({ to: "budi@x.test", cc: "", bcc: "", subject: "Lama", html: "<p>Isi lama</p>", inReplyTo: "m1" }));
    localStorage.setItem(`lettra.draft.server.${A}`, "srv-1");
    const [d] = listDrafts([A]);
    expect(loadDraft(A, d.id)).toMatchObject({ to: "budi@x.test", subject: "Lama", html: "<p>Isi lama</p>", inReplyTo: "m1" });
    expect(serverIdOf(A, d.id)).toBe("srv-1");
    expect(localStorage.getItem(`lettra.draft.${A}`)).toBeNull();
    expect(localStorage.getItem(`lettra.draft.server.${A}`)).toBeNull();
    expect(listDrafts([A])).toHaveLength(1);
  });

  it("draft lama tetap dipindah walau dua salinan tidak muat", () => {
    localStorage.setItem(`lettra.draft.${A}`, JSON.stringify({ ...kosong, html: "x".repeat(3000) }));
    penuh(4000);
    const [d] = listDrafts([A]);
    expect(d.unsaved).toBe(false);
    expect(loadDraft(A, d.id)!.html).toHaveLength(3000);
  });

  it("draft lama yang hanya berisi tanda tangan tidak ikut", () => {
    localStorage.setItem(`lettra.draft.${A}`, JSON.stringify({ ...kosong, html: "<p><br></p><div data-signature>--<br>Uji</div>" }));
    expect(listDrafts([A])).toEqual([]);
    expect(localStorage.getItem(`lettra.draft.${A}`)).toBeNull();
  });

  it("penyimpanan penuh: tulisan tetap ada selama aplikasi terbuka, dan pemanggil diberi tahu", () => {
    penuh(1000);
    expect(saveDraft(A, "g", { ...kosong, subject: "Gambar", html: "x".repeat(5000) })).toBe("memory");
    expect(listDrafts([A])).toMatchObject([{ subject: "Gambar", unsaved: true }]);
    expect(loadDraft(A, "g")!.html).toHaveLength(5000);
  });

  it("lampiran yang tidak muat tidak menggagalkan penyimpanan tulisan", () => {
    penuh(1500);
    const files = [berkas(1200)];
    expect(saveDraft(A, "f", { ...kosong, files, html: "y".repeat(20) })).toBe("ok");
    expect(saveDraft(A, "f", { ...kosong, files, html: "y".repeat(600) })).toBe("noFiles");
    expect(localStorage.getItem(`lettra.drafts.${A}|f`)).toContain("y".repeat(600));
    expect(loadDraft(A, "f")!.files).toEqual(files);
  });

  it("setelah dibuka lagi, lampiran yang hilang disebut namanya", () => {
    localStorage.setItem(`lettra.drafts.${A}|h`, `${JSON.stringify({ ...kosong, savedAt: "2026-12-01T00:00:00Z", fileNames: ["a.pdf"] })}\n<p>x</p>`);
    expect(loadDraft(A, "h")).toMatchObject({ html: "<p>x</p>", missingFiles: ["a.pdf"] });
  });
});

describe("draft di server", () => {
  it("dua draft memakai dua id server", async () => {
    const b = server(["s1", "s2", "s1b"]);
    saveDraft(A, "1", kosong); saveDraft(A, "2", kosong);
    await pushDraft(b, "1", isi); await pushDraft(b, "2", isi); await pushDraft(b, "1", isi);
    expect(b.saveDraft.mock.calls.map((c: unknown[]) => (c[0] as { id: string | null }).id)).toEqual([null, null, "s1"]);
    dropDraft(b, "1");
    await vi.waitFor(() => expect(b.discardDraft.mock.calls).toEqual([["s1b"]]));
    expect(serverIdOf(A, "2")).toBe("s2");
  });

  it("ditutup dua kali beruntun tidak membuat dua draft di server", async () => {
    const b = server(["s1", "s1"]);
    saveDraft(A, "1", kosong);
    await Promise.all([pushDraft(b, "1", isi), pushDraft(b, "1", isi)]);
    expect((b.saveDraft.mock.calls[1][0] as { id: string }).id).toBe("s1");
  });

  it("dibuang saat masih dikirim ke server: salinan servernya ikut dibuang", async () => {
    const b = server(["s9"]);
    saveDraft(A, "1", kosong);
    const jalan = pushDraft(b, "1", isi);
    await Promise.resolve();
    dropDraft(b, "1");
    await jalan;
    expect(b.discardDraft).toHaveBeenCalledWith("s9");
    expect(listDrafts([A])).toEqual([]);
  });

  it("draft yang belum lengkap di komputer tidak mencatat id server secara permanen", async () => {
    penuh(1000);
    saveDraft(A, "g", { ...kosong, html: "x".repeat(5000) });
    await pushDraft(server(["s1"]), "g", isi);
    expect(serverIdOf(A, "g")).toBe("s1");
    expect(localStorage.getItem(`lettra.drafts.${A}|g|server`)).toBeNull();
  });
});

describe("lampiran yang tidak muat", () => {
  it("tetap diperingatkan setiap kali dibuka, sampai dilampirkan lagi", () => {
    saveDraft(A, "m", { ...kosong, files: [berkas(10)] });
    localStorage.removeItem(`lettra.drafts.${A}|m|files`);
    saveDraft(A, "m", { ...kosong, files: [], missingFiles: ["besar.pdf"] });
    const lagi = loadDraft(A, "m")!;
    expect(lagi.missingFiles).toEqual(["besar.pdf"]);
    saveDraft(A, "m", { ...lagi, files: [berkas(10)] });
    expect(loadDraft(A, "m")!.missingFiles).toBeUndefined();
  });
});
