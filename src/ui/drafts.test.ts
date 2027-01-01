import { describe, expect, it } from "vitest";
import { extractCidImages } from "./composeHelpers";
import { draftFromMailto, draftFromOutgoing } from "./drafts";

describe("draftFromMailto", () => {
  it("meng-escape HTML dan mengganti baris baru", () => {
    const hasil = draftFromMailto({ to: "a@x.test", cc: "", bcc: "", subject: "Halo", body: "<b>hai</b>\nbis" });
    expect(hasil.html).toBe("&lt;b&gt;hai&lt;/b&gt;<br>bis");
  });

  it("meneruskan alamat dan subjek", () => {
    const hasil = draftFromMailto({ to: "a@x.test, b@x.test", cc: "c@x.test", bcc: "", subject: "Rapat", body: "" });
    expect(hasil.to).toBe("a@x.test, b@x.test");
    expect(hasil.cc).toBe("c@x.test");
    expect(hasil.subject).toBe("Rapat");
  });
});

describe("draftFromOutgoing", () => {
  it("mengembalikan semua isian, lampiran, dan gambar tempelan", () => {
    const berkas = { name: "a.pdf", mime: "application/pdf", data: "QUJD" };
    const terusan = { name: "b.pdf", mime: "application/pdf", data: "", blobId: "b1" };
    const isian = { to: "a@x.test", cc: "c@x.test", bcc: "d@x.test", subject: "Re: Halo", inReplyTo: "m@x.test", identityId: "b", holdSeconds: 20, requestReceipt: true, priority: "high", replyTo: "r@x.test" };
    const html = '<p>Hai</p><img src="cid:g1">';
    const d = draftFromOutgoing({ ...isian, html, text: "Hai", attachments: [berkas, terusan, { name: "g.png", mime: "image/png", data: "iVBO", cid: "g1" }] });
    expect(d).toMatchObject({ ...isian, files: [berkas, terusan] });
    // Dikirim lagi, gambarnya kembali menjadi lampiran yang sama.
    expect(extractCidImages(d.html)).toEqual({ html, images: [{ cid: "g1", mime: "image/png", data: "iVBO" }] });
  });
});

it("Bcc dari tautan mailto ikut", () => {
  expect(draftFromMailto({ to: "a@x.test", cc: "", bcc: "arsip@x.test", subject: "", body: "" }).bcc).toBe("arsip@x.test");
});
