import { useEffect, useRef } from "react";

/// Tautan di dalam iframe tidak boleh menavigasi iframe-nya (isi email bisa tertimpa
/// halaman web). Klik ditahan, lalu URL dikirim ke induk lewat postMessage.
export const LINK_SCRIPT_BODY = `document.addEventListener("click",function(e){var t=e.target;var a=t&&t.closest?t.closest("a[href]"):null;if(!a)return;e.preventDefault();parent.postMessage({lettra:"link",href:a.getAttribute("href")||""},"*");});`;

/// Hash SHA-256 dari LINK_SCRIPT_BODY. CSP hanya mengizinkan skrip ini, jadi skrip atau
/// event handler lain yang lolos dari sanitasi tidak bisa jalan. Test memeriksa kecocokannya;
/// kalau LINK_SCRIPT_BODY diubah, hitung ulang hash-nya.
const LINK_SCRIPT_HASH = "sha256-aCVB8JU7fSBJnU8DOSJjUK5GNtVDObN00SldqBhe+44=";

export function buildDoc(html: string, allowRemote: boolean): string {
  const img = allowRemote ? "data: https:" : "data:";
  const csp = `default-src 'none'; style-src 'unsafe-inline'; script-src '${LINK_SCRIPT_HASH}'; img-src ${img};`;
  return `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${csp}"><style>body{font:14px/1.6 system-ui,sans-serif;color:#16181d;margin:8px 2px;overflow-wrap:anywhere}img{max-width:100%;height:auto}</style>${html}<script>${LINK_SCRIPT_BODY}</script>`;
}

export function MailFrame({ html, allowRemote, onOpenLink }: {
  html: string; allowRemote: boolean; onOpenLink?: (url: string) => void;
}) {
  const frame = useRef<HTMLIFrameElement>(null);

  useEffect(() => {
    if (!onOpenLink) return;
    function onMessage(e: MessageEvent) {
      // Iframe email berorigin opaque, jadi origin tidak bisa dipakai. Identitas jendelanya bisa:
      // hanya pesan dari iframe ini yang diproses.
      if (!frame.current || e.source !== frame.current.contentWindow) return;
      const data = e.data as { lettra?: string; href?: unknown } | null;
      if (!data || typeof data !== "object" || data.lettra !== "link" || typeof data.href !== "string") return;
      const url = data.href.trim();
      if (/^(https?:|mailto:)/i.test(url)) onOpenLink?.(url);
    }
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [onOpenLink]);

  return <iframe ref={frame} title="Isi email" className="mail-body" sandbox="allow-scripts" srcDoc={buildDoc(html, allowRemote)} />;
}
