import { render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { LINK_SCRIPT_BODY, MailFrame, buildDoc } from "./MailFrame";

describe("MailFrame", () => {
  it("CSP hanya mengizinkan skrip penahan tautan lewat hash, tanpa unsafe-inline untuk skrip", async () => {
    const doc = buildDoc("<p>hai</p>", false);
    const csp = /Content-Security-Policy" content="([^"]*)"/.exec(doc)![1];
    const script = csp.split(";").map((d) => d.trim()).find((d) => d.startsWith("script-src"))!;
    expect(script).not.toContain("unsafe-inline");
    const digest = await globalThis.crypto.subtle.digest("SHA-256", new TextEncoder().encode(LINK_SCRIPT_BODY));
    const hash = btoa(String.fromCharCode(...new Uint8Array(digest)));
    expect(script).toBe(`script-src 'sha256-${hash}'`);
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
    const msg = { lettra: "link", href: "https://a.test/" };

    window.dispatchEvent(new MessageEvent("message", { data: msg, source: window }));
    expect(open).not.toHaveBeenCalled();

    window.dispatchEvent(new MessageEvent("message", { data: msg, source: frame.contentWindow }));
    expect(open).toHaveBeenCalledWith("https://a.test/");

    window.dispatchEvent(new MessageEvent("message", { data: { lettra: "link", href: "javascript:alert(1)" }, source: frame.contentWindow }));
    expect(open).toHaveBeenCalledTimes(1);
  });
});
