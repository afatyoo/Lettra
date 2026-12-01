import { useEffect, useRef } from "react";

/// Tautan di dalam iframe tidak boleh menavigasi iframe-nya (isi email bisa tertimpa
/// halaman web). Klik ditahan, lalu URL dikirim ke induk lewat postMessage.
const LINK_SCRIPT = `<script>document.addEventListener("click",function(e){var t=e.target;var a=t&&t.closest?t.closest("a[href]"):null;if(!a)return;e.preventDefault();parent.postMessage({lettra:"link",href:a.getAttribute("href")||""},"*");});</script>`;

export function MailFrame({ html, allowRemote, onOpenLink }: {
  html: string; allowRemote: boolean; onOpenLink?: (url: string) => void;
}) {
  const frame = useRef<HTMLIFrameElement>(null);
  const img = allowRemote ? "data: https:" : "data:";
  const doc = `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src ${img}"><style>body{font:14px/1.6 system-ui,sans-serif;color:#16181d;margin:8px 2px;overflow-wrap:anywhere}img{max-width:100%;height:auto}</style>${html}${LINK_SCRIPT}`;

  useEffect(() => {
    if (!onOpenLink) return;
    function onMessage(e: MessageEvent) {
      // Iframe email memakai origin opaque (sandbox tanpa allow-same-origin), jadi
      // identitas `e.source` tidak selalu bisa dibandingkan. Cukup cocokkan bentuk pesan
      // dan skema URL; pengirim lain tidak memakai penanda `lettra`.
      const data = e.data as { lettra?: string; href?: unknown } | null;
      if (!data || typeof data !== "object" || data.lettra !== "link" || typeof data.href !== "string") return;
      const url = data.href.trim();
      if (/^(https?:|mailto:)/i.test(url)) onOpenLink?.(url);
    }
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [onOpenLink]);

  return <iframe ref={frame} title="Isi email" className="mail-body" sandbox="allow-scripts" srcDoc={doc} />;
}
