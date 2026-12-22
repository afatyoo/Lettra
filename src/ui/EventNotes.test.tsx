import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { Backend } from "../data/backend";
import { EventNotes, eventText, splitLinks } from "./EventNotes";

describe("isi acara", () => {
  it("HTML jadi teks dan alamat di balik tautan tetap terlihat", () => {
    const text = eventText('<p>Halo &amp; selamat</p><script>x()</script><p><a href="https://contoh.test/a">Gabung</a></p>');
    expect(text).toContain("Halo & selamat");
    expect(text).toContain("Gabung https://contoh.test/a");
    expect(text).not.toContain("x()");
    // Teks biasa dengan tanda kurang dari tidak dianggap HTML.
    expect(eventText("a < b\nc > d")).toBe("a < b\nc > d");
  });

  it("tanda baca di ujung alamat tidak ikut jadi tautan", () => {
    const links = (s: string) => splitLinks(s).filter((p) => p.link).map((p) => p.text);
    expect(links("Lihat (https://contoh.test/a), atau https://contoh.test/b.")).toEqual(["https://contoh.test/a", "https://contoh.test/b"]);
    expect(splitLinks("Lihat (https://contoh.test/a).").map((p) => p.text).join("")).toBe("Lihat (https://contoh.test/a).");
  });

  it("tautan biasa langsung dibuka, yang mencurigakan ditanya dulu", () => {
    const openLink = vi.fn(async () => {});
    render(<EventNotes backend={{ openLink } as unknown as Backend} description={"Bahan https://contoh.test/a dan http://192.168.1.5/x"} />);
    fireEvent.click(screen.getByRole("button", { name: "https://contoh.test/a" }));
    expect(openLink).toHaveBeenCalledWith("https://contoh.test/a");
    fireEvent.click(screen.getByRole("button", { name: "http://192.168.1.5/x" }));
    expect(openLink).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Ya, buka" }));
    expect(openLink).toHaveBeenLastCalledWith("http://192.168.1.5/x");
  });
});
