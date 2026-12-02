import { describe, expect, it } from "vitest";
import { chips, formatSearch, parseSearch } from "./searchQuery";

describe("parseSearch", () => {
  it("kata bebas menjadi text", () => {
    expect(parseSearch("rapat mingguan")).toMatchObject({ text: "rapat mingguan" });
  });

  it("operator dasar", () => {
    const f = parseSearch("from:budi to:sari subject:rapat");
    expect(f.from).toBe("budi");
    expect(f.to).toBe("sari");
    expect(f.subject).toBe("rapat");
  });

  it("nilai berisi spasi memakai kutip", () => {
    expect(parseSearch('subject:"rapat mingguan"').subject).toBe("rapat mingguan");
  });

  it("has, is, larger", () => {
    const f = parseSearch("has:attachment is:unread is:starred larger:2");
    expect(f.hasAttachment).toBe(true);
    expect(f.unread).toBe(true);
    expect(f.flagged).toBe(true);
    expect(f.minSizeKb).toBe(2048);
  });

  it("tanggal valid dan tidak valid", () => {
    expect(parseSearch("after:2026-11-01").after).toBe("2026-11-01");
    expect(parseSearch("before:2026-12-01").before).toBe("2026-12-01");
    expect(parseSearch("before:1-12-2026").before).toBeUndefined();
    expect(parseSearch("before:1-12-2026").text).toBe("before:1-12-2026");
  });

  it("in dan label", () => {
    const f = parseSearch("in:sent label:proyek");
    expect(f.folder).toBe("sent");
    expect(f.label).toBe("proyek");
  });

  it("operator tidak dikenal tetap teks", () => {
    expect(parseSearch("warna:biru").text).toBe("warna:biru");
  });

  it("bolak-balik stabil", () => {
    const awal = 'rapat from:budi subject:"rapat mingguan" has:attachment in:sent';
    expect(parseSearch(formatSearch(parseSearch(awal)))).toEqual(parseSearch(awal));
  });
});

describe("chips", () => {
  it("meringkas filter", () => {
    const list = chips({ text: "rapat", unread: true, folder: "sent" });
    expect(list.map((c) => c.text)).toEqual(["rapat", "Belum dibaca", "Folder sent"]);
  });
});
