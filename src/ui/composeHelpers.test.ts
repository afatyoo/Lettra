import { describe, expect, it } from "vitest";
import { extractCidImages, fileSizeLabel, linkUrl, mentionsAttachment } from "./composeHelpers";

describe("mentionsAttachment", () => {
  it("mengenali kata lampiran bahasa Indonesia dan Inggris", () => {
    expect(mentionsAttachment("Terlampir laporannya ya")).toBe(true);
    expect(mentionsAttachment("Silakan cek lampiran")).toBe(true);
    expect(mentionsAttachment("Saya lampirkan berkasnya")).toBe(true);
    expect(mentionsAttachment("Please see the attached file")).toBe(true);
    expect(mentionsAttachment("Attachment sudah dikirim")).toBe(true);
  });

  it("tidak menandai teks biasa", () => {
    expect(mentionsAttachment("Rapat jam 10 ya")).toBe(false);
    expect(mentionsAttachment("")).toBe(false);
  });

  it("mengabaikan baris kutipan", () => {
    const teks = "Oke siap\nPada Selasa, 1 Desember 2026 pukul 20.30, Budi menulis:\nTerlampir ya";
    expect(mentionsAttachment(teks)).toBe(false);
  });

  it("mengabaikan baris kutipan bahasa Inggris", () => {
    const quoted = "Thanks\n\nOn Friday, 25 December 2026, 12:09, Budi wrote:\n\nSee the attached file";
    expect(mentionsAttachment(quoted)).toBe(false);
    expect(mentionsAttachment(`Attached is mine. ${quoted}`)).toBe(true);
  });

  it("mengabaikan isi blockquote", () => {
    expect(mentionsAttachment("Oke<blockquote>terlampir ya</blockquote>")).toBe(false);
  });

  it("tetap mendeteksi kata sebelum kutipan", () => {
    expect(mentionsAttachment("Lampiran ada di email ini<blockquote>apa saja</blockquote>")).toBe(true);
  });
});

describe("extractCidImages", () => {
  it("mengubah gambar tempel menjadi cid", () => {
    const hasil = extractCidImages('<p>hai</p><img data-cid="img-1" src="data:image/png;base64,AAAA">');
    expect(hasil.html).toBe('<p>hai</p><img src="cid:img-1">');
    expect(hasil.images).toEqual([{ cid: "img-1", mime: "image/png", data: "AAAA" }]);
  });

  it("menerima jpeg, gif, dan webp", () => {
    for (const mime of ["image/jpeg", "image/gif", "image/webp"]) {
      const hasil = extractCidImages(`<img data-cid="x" src="data:${mime};base64,BBBB">`);
      expect(hasil.images[0].mime).toBe(mime);
    }
  });

  it("membuang gambar dengan jenis lain", () => {
    const hasil = extractCidImages('<img data-cid="x" src="data:text/html;base64,AAAA">');
    expect(hasil.html).toBe("");
    expect(hasil.images).toHaveLength(0);
  });

  it("membiarkan gambar tanpa data-cid", () => {
    const tag = '<img src="https://contoh.test/a.png">';
    expect(extractCidImages(tag).html).toBe(tag);
  });
});

describe("fileSizeLabel", () => {
  it("memakai satuan yang masuk akal", () => {
    expect(fileSizeLabel(512)).toBe("512 B");
    expect(fileSizeLabel(2048)).toBe("2 KB");
    expect(fileSizeLabel(2 * 1048576)).toBe("2.0 MB");
  });
});

describe("linkUrl", () => {
  it("melengkapi domain dan alamat email", () => {
    expect(linkUrl(" contoh.com ")).toBe("https://contoh.com");
    expect(linkUrl("www.contoh.co.id:8443/a?b=c#d")).toBe("https://www.contoh.co.id:8443/a?b=c#d");
    expect(linkUrl("budi@contoh.com")).toBe("mailto:budi@contoh.com");
    expect(linkUrl("http://192.168.1.1/x")).toBe("http://192.168.1.1/x");
    expect(linkUrl("mailto:budi@contoh.com")).toBe("mailto:budi@contoh.com");
  });
  it("menolak skema lain dan teks biasa", () => {
    for (const x of ["javascript:alert(1)", "javascript:contoh.com", "data:text/html,x.com", "file:///etc/passwd", "contoh.com:javascript", "halo", "dua kata.com", "1.5", "https://", ""]) expect(linkUrl(x), x).toBeNull();
  });
});
