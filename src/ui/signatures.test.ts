import { describe, expect, it } from "vitest";
import { parseLibrary, signatureText } from "./signatures";

describe("kumpulan tanda tangan", () => {
  it("setelan lama satu teks jadi satu tanda tangan untuk semua", () => {
    const lib = parseLibrary({ signature: "Budi" }, "Tanda tangan");
    expect(lib.list).toEqual([{ id: "default", name: "Tanda tangan", text: "Budi" }]);
    expect(signatureText(lib, "new")).toBe("Budi");
    expect(signatureText(lib, "reply")).toBe("Budi");
  });
  it("email baru dan balasan bisa memakai tanda tangan berbeda", () => {
    const raw = JSON.stringify({ list: [{ id: "a", name: "Kantor", text: "A" }, { id: "b", name: "Pendek", text: "B" }], newId: "a", replyId: "b" });
    const lib = parseLibrary({ signatures: raw, signature: "A" }, "x");
    expect(signatureText(lib, "new")).toBe("A");
    expect(signatureText(lib, "reply")).toBe("B");
  });
  it("id pemakaian yang tidak ada dibuang, isi rusak jatuh ke setelan lama", () => {
    const raw = JSON.stringify({ list: [{ id: "a", name: "K", text: "A" }], newId: "hilang", replyId: null });
    expect(parseLibrary({ signatures: raw }, "x").newId).toBeNull();
    expect(parseLibrary({ signatures: "{rusak", signature: "Lama" }, "x").list[0].text).toBe("Lama");
  });
});

import { sanitizeSignatureHtml, signatureBlock, signatureFor } from "./signatures";
describe("tanda tangan berformat dan per identitas", () => {
  const raw = JSON.stringify({
    list: [{ id: "a", name: "Excellent", text: "A", html: "<b>A</b>" }, { id: "b", name: "Aktiva", text: "B" }],
    newId: "a", replyId: "a", byIdentity: { "id-aktiva": { newId: "b", replyId: null } },
  });
  it("identitas yang diatur khusus memakai pilihannya sendiri, lainnya pilihan umum", () => {
    const lib = parseLibrary({ signatures: raw }, "x");
    expect(signatureFor(lib, "new", "id-aktiva")?.id).toBe("b");
    expect(signatureFor(lib, "reply", "id-aktiva")).toBeNull();
    expect(signatureFor(lib, "new", "id-lain")?.id).toBe("a");
  });
  it("blok HTML dipakai apa adanya, blok teks di-escape", () => {
    const lib = parseLibrary({ signatures: raw }, "x");
    expect(signatureBlock(lib.list[0])).toBe("<div data-signature>--<br><b>A</b></div>");
    expect(signatureBlock({ id: "t", name: "t", text: "<x>\nB" })).toBe("<div data-signature>--<br>&lt;x&gt;<br>B</div>");
  });
  it("membuang skrip, event handler, dan URL berbahaya", () => {
    const bersih = sanitizeSignatureHtml('<b onclick="x()">Hai</b><script>alert(1)</script><a href="javascript:x">l</a><img src="http://a/b.png"><img src="data:image/png;base64,AAAA" data-cid="c1">');
    expect(bersih).not.toMatch(/script|onclick|javascript|http:/);
    expect(bersih).toContain("<b>Hai</b>");
    expect(bersih).toContain('src="data:image/png;base64,AAAA"');
  });
  it("anak dari tag tak dikenal ikut dibersihkan saat pembungkusnya dibuka", () => {
    const bersih = sanitizeSignatureHtml('<custom><img src="data:image/png;base64,AAAA" onerror="alert(1)"><a href="javascript:x" onclick="y()">l</a></custom><svg><script>1</script></svg><x><y><b onmouseover="z()">t</b></y></x>');
    expect(bersih).not.toMatch(/onerror|onclick|onmouseover|javascript|script|svg/i);
    expect(bersih).toContain("<b>t</b>");
    expect(bersih).toContain('src="data:image/png;base64,AAAA"');
  });
  it("menyimpan data-cid, tautan aman, dan gambar https; membuang gaya url() dan gambar data non-gambar", () => {
    const bersih = sanitizeSignatureHtml('<img src="data:image/png;base64,AAAA" data-cid="c1" data-x="1"><a href="mailto:a@b.c">m</a><img src="https://a/b.png"><img src="data:text/html;base64,AAAA"><span style="background:url(x)">s</span><a href="vbscript:x">v</a>');
    expect(bersih).toContain('data-cid="c1"');
    expect(bersih).not.toContain("data-x");
    expect(bersih).toContain('href="mailto:a@b.c"');
    expect(bersih).toContain('src="https://a/b.png"');
    expect(bersih).not.toMatch(/text\/html|url\(|vbscript/);
  });
});
