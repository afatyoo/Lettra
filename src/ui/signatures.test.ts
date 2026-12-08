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
