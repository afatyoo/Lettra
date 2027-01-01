/// <reference types="node" />
import { readFileSync } from "node:fs";
import { act, render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { LINK_SCRIPT_BODY, MailFrame, buildDoc, canDarken } from "./MailFrame";

describe("MailFrame", () => {
  it("CSP hanya mengizinkan skrip penahan tautan lewat hash, tanpa unsafe-inline untuk skrip", async () => {
    const doc = buildDoc("<p>hai</p>", false);
    const csp = /Content-Security-Policy" content="([^"]*)"/.exec(doc)![1];
    const script = csp.split(";").map((d) => d.trim()).find((d) => d.startsWith("script-src"))!;
    expect(script).not.toContain("unsafe-inline");
    const digest = await globalThis.crypto.subtle.digest("SHA-256", new TextEncoder().encode(LINK_SCRIPT_BODY));
    const hash = btoa(String.fromCharCode(...new Uint8Array(digest)));
    expect(script).toBe(`script-src 'sha256-${hash}'`);
    // Iframe srcdoc mewarisi CSP aplikasi: tanpa hash yang sama di sana, tautan dan tinggi isi email mati di hasil build.
    const app = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).app.security.csp as string;
    expect(app).toContain(`script-src 'self' 'sha256-${hash}'`);
  });

  it("skrip yang diselipkan dalam isi email tidak sama dengan skrip yang dipercaya", () => {
    const doc = buildDoc('<script>alert(1)</script><img src="x" onerror="alert(2)">', false);
    expect(doc).toContain(`<script>${LINK_SCRIPT_BODY}</script>`);
    expect(doc).not.toContain("unsafe-hashes");
  });

  it("gambar luar hanya diizinkan kalau diminta", () => {
    expect(buildDoc("", false)).toContain("img-src data:;");
    expect(buildDoc("", true)).toContain("img-src data: https:;");
  });

  it("pesan dari jendela selain iframe email diabaikan", () => {
    const open = vi.fn();
    const { container } = render(<MailFrame html="<a href='https://a.test'>a</a>" allowRemote={false} onOpenLink={open} />);
    const frame = container.querySelector("iframe")!;
    const msg = { lettra: "link", href: "https://a.test/", text: "a" };

    window.dispatchEvent(new MessageEvent("message", { data: msg, source: window }));
    expect(open).not.toHaveBeenCalled();

    window.dispatchEvent(new MessageEvent("message", { data: msg, source: frame.contentWindow }));
    expect(open).toHaveBeenCalledWith("https://a.test/", "a");

    window.dispatchEvent(new MessageEvent("message", { data: { lettra: "link", href: "javascript:alert(1)" }, source: frame.contentWindow }));
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("klik tautan mengirim juga teksnya, supaya alamat palsu dikenali", () => {
    const post = vi.spyOn(window, "postMessage").mockImplementation(() => {});
    const a = document.createElement("a");
    a.href = "https://jahat.test/";
    a.innerHTML = "<b>bank.test</b>";
    document.body.append(a);
    new Function(LINK_SCRIPT_BODY)();
    a.firstElementChild!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    expect(post).toHaveBeenCalledWith({ lettra: "link", href: "https://jahat.test/", text: "bank.test" }, "*");
    post.mockRestore();
    a.remove();
  });

  it("iframe baru terlihat setelah isinya melapor, juga saat pindah email", () => {
    const { container, rerender } = render(<MailFrame html="<p>satu</p>" allowRemote={false} />);
    const frame = container.querySelector("iframe")!;
    const report = () => act(() => { window.dispatchEvent(new MessageEvent("message", { data: { lettra: "height", height: 120 }, source: frame.contentWindow })); });
    expect(frame.style.visibility).toBe("hidden");
    report();
    expect(frame.style.visibility).toBe("");
    expect(frame.style.height).toBe("120px");
    rerender(<MailFrame html="<p>dua</p>" allowRemote={false} />);
    expect(frame.style.visibility).toBe("hidden");
    report();
    expect(frame.style.visibility).toBe("");
  });
});

describe("email gelap", () => {
  it("teks biasa boleh digelapkan, HTML berwarna tidak", () => {
    expect(canDarken("<p>Halo,<br>apa kabar <b>Budi</b></p>")).toBe(true);
    expect(canDarken('<div style="white-space:pre-wrap;font-family:system-ui">Teks biasa</div>')).toBe(true);
    expect(canDarken('<div style="white-space:pre-wrap;font-family:system-ui"><p style="color:red">x</p></div>')).toBe(false);
    expect(canDarken('<p style="color:red">Promo</p>')).toBe(false);
    expect(canDarken("<table bgcolor=#fff><tr><td>x</td></tr></table>")).toBe(false);
  });
  it("dokumen gelap memakai latar gelap", () => {
    expect(buildDoc("<p>x</p>", false, true)).toContain("background:#18191c");
    expect(buildDoc("<p>x</p>", false)).not.toContain("#18191c");
  });
});
