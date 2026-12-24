import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { Backend } from "../data/backend";
import { Composer, emptyDraft } from "./Composer";
import { Recipients, splitAddresses, validAddress, wrongAddresses } from "./Recipients";

let value = "";
function Coba({ awal = "", saran = [] as string[] }) {
  const [v, setV] = useState(awal);
  value = v;
  return <Recipients id="to" label="Kepada" value={v} onChange={setV} addresses={saran} autoFocus />;
}
const kolom = () => screen.getByLabelText("Kepada") as HTMLInputElement;
const ketik = (v: string) => fireEvent.change(kolom(), { target: { value: v } });
const tekan = (key: string, more = {}) => fireEvent.keyDown(kolom(), { key, ...more });
const kotak = () => Array.from(document.querySelectorAll(".rcpt-name")).map((x) => x.textContent);

describe("alamat", () => {
  it("dipisah seperti di Rust, koma dalam kutip milik nama", () => {
    expect(splitAddresses(`"Uji, Budi" <budi@x.test>; ani@x.test,, `)).toEqual(["Uji Budi <budi@x.test>", "ani@x.test"]);
  });
  it.each([["a@x.test", true], ["Budi <a@x.test>", true], ["a@localhost", true], ["budi", false], ["a@", false], ["@x.test", false], ["a b@x.test", false], ["a@x..test", false], ["a@x.test.", false], ["Budi <budi>", false], ["a@b@c", false]])("%s sah: %s", (a, ok) => {
    expect(validAddress(a)).toBe(ok);
  });
  it("mengumpulkan yang salah dari semua kolom", () => {
    expect(wrongAddresses("a@x.test, budi", "", "x@")).toEqual(["budi", "x@"]);
  });
});

describe("kolom penerima", () => {
  it("koma, Enter, Tab, dan spasi menutup alamat; yang sedang diketik tetap ikut", () => {
    render(<Coba />);
    ketik("a@x.test,");
    ketik("b@x.test");
    tekan("Enter");
    ketik("c@x.test");
    tekan("Tab");
    ketik("d@x.test ");
    ketik("e@x");
    expect(kotak()).toEqual(["a@x.test", "b@x.test", "c@x.test", "d@x.test"]);
    expect(value).toBe("a@x.test, b@x.test, c@x.test, d@x.test, e@x");
  });

  it("nama dengan spasi atau koma dalam kutip tidak terpotong", () => {
    render(<Coba />);
    ketik("Budi Uji ");
    expect(kotak()).toEqual([]);
    ketik(`"Uji, Budi" <budi@x.test>,`);
    expect(kotak()).toEqual(["Uji Budi"]);
    expect(value).toBe("Uji Budi <budi@x.test>");
  });

  it("dihapus dengan sekali klik, atau Backspace dua kali", () => {
    render(<Coba awal="a@x.test, b@x.test, c@x.test" />);
    fireEvent.click(screen.getByRole("button", { name: "Hapus b@x.test" }));
    expect(value).toBe("a@x.test, c@x.test");
    tekan("Backspace");
    expect(value).toBe("a@x.test, c@x.test");
    tekan("Backspace");
    expect(value).toBe("a@x.test");
  });

  it("alamat salah merah, dan bisa dibetulkan dengan diklik", () => {
    render(<Coba awal="budi@, a@x.test" />);
    expect(document.querySelectorAll(".rcpt.bad")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: /^budi@: Alamat ini belum benar/ }));
    expect(kolom().value).toBe("budi@");
    ketik("budi@x.test");
    fireEvent.blur(kolom());
    expect(document.querySelector(".rcpt.bad")).toBeNull();
    expect(value).toBe("a@x.test, budi@x.test");
  });

  it("alamat yang sama tidak diulang, tempelan banyak alamat langsung jadi kotak", () => {
    render(<Coba awal="a@x.test" />);
    fireEvent.paste(kolom(), { clipboardData: { getData: () => "A@x.test\nBudi <b@x.test>; c@x.test" } });
    expect(kotak()).toEqual(["a@x.test", "Budi", "c@x.test"]);
  });

  it("saran dipilih dengan papan ketik; Esc menutup sarannya saja", () => {
    render(<Coba saran={["budi@x.test", "budi@y.test"]} />);
    fireEvent.focus(kolom());
    ketik("bud");
    expect(screen.getAllByRole("option")).toHaveLength(2);
    tekan("ArrowDown");
    tekan("Enter");
    expect(value).toBe("budi@y.test");
    ketik("bud");
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["budi@x.test"]);
    expect(tekan("Escape")).toBe(false);
    expect(screen.queryByRole("option")).toBeNull();
  });

  it("email dengan alamat salah tidak dikirim dan alasannya disebut", async () => {
    const send = vi.fn(async () => 1);
    const backend = { account: "saya@x.test", send, identities: async () => [], settings: async () => ({}) } as unknown as Backend;
    render(<Composer draft={{ ...emptyDraft, to: "a@x.test, budi" }} backend={backend} addresses={[]} onClose={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: /^Kirim$/ }));
    expect(screen.getByRole("alert").textContent).toBe("Alamat ini belum benar: budi");
    expect(send).not.toHaveBeenCalled();
  });
});
