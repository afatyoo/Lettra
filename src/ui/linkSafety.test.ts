import { describe, expect, it } from "vitest";
import { assessLink } from "./linkSafety";

describe("assessLink", () => {
  it("aman kalau teks dan tujuan cocok", () => {
    expect(assessLink("https://contoh.test/berita", "https://contoh.test/berita")).toEqual({ level: "ok", reasons: [] });
    expect(assessLink("Klik di sini", "https://contoh.test")).toEqual({ level: "ok", reasons: [] });
  });

  it("memperingatkan teks berbeda dengan tujuan", () => {
    const hasil = assessLink("https://bank.test", "https://jahat.test/masuk");
    expect(hasil.level).toBe("warn");
    expect(hasil.reasons).toContain("Teks tautan berbeda dengan alamat tujuan");
  });

  it("memperingatkan alamat IP", () => {
    expect(assessLink("klik", "http://192.168.1.1/masuk").reasons).toContain("Tautan menuju alamat IP");
  });

  it("memperingatkan punycode", () => {
    expect(assessLink("klik", "https://xn--80ak6aa92e.test").reasons).toContain("Nama domain memakai punycode");
  });

  it("memperingatkan userinfo", () => {
    expect(assessLink("klik", "https://bank.test@jahat.test/masuk").reasons)
      .toContain("Alamat menyembunyikan bagian sebelum @");
  });

  it("memperingatkan http tanpa https", () => {
    expect(assessLink("klik", "http://contoh.test").reasons).toContain("Tautan tidak memakai HTTPS");
  });

  it("teks yang bukan URL tidak dibandingkan", () => {
    expect(assessLink("Halo semuanya", "https://contoh.test/berita")).toEqual({ level: "ok", reasons: [] });
  });

  it("alamat tidak valid tetap diperingatkan", () => {
    expect(assessLink("klik", "bukan-url").level).toBe("warn");
  });
});
