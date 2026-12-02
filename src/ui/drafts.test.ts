import { describe, expect, it } from "vitest";
import { draftFromMailto } from "./drafts";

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
