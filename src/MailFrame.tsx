import { useEffect, useRef, useState } from "react";

/// Tautan di dalam iframe tidak boleh menavigasi iframe-nya (isi email bisa tertimpa
/// halaman web). Klik ditahan, lalu URL dikirim ke induk lewat postMessage.
export const LINK_SCRIPT_BODY = `document.addEventListener("click",function(e){var t=e.target;var a=t&&t.closest?t.closest("a[href]"):null;if(!a)return;e.preventDefault();parent.postMessage({lettra:"link",href:a.getAttribute("href")||""},"*");});`;

/// Hash SHA-256 dari LINK_SCRIPT_BODY. CSP hanya mengizinkan skrip ini, jadi skrip atau
/// event handler lain yang lolos dari sanitasi tidak bisa jalan. Test memeriksa kecocokannya;
/// kalau LINK_SCRIPT_BODY diubah, hitung ulang hash-nya.
const LINK_SCRIPT_HASH = "sha256-aCVB8JU7fSBJnU8DOSJjUK5GNtVDObN00SldqBhe+44=";

/// Email tanpa warna atau tata letak sendiri (teks biasa, atau HTML sederhana) aman digelapkan.
/// Email HTML yang mengatur warna, latar, atau tabel tetap di latar putih supaya tidak rusak.
export function canDarken(html: string): boolean {
  return !/<style|style\s*=|bgcolor|\scolor\s*=|background|<table|<img/i.test(html);
}

export function buildDoc(html: string, allowRemote: boolean, dark = false): string {
  const img = allowRemote ? "data: https:" : "data:";
  const csp = `default-src 'none'; style-src 'unsafe-inline'; script-src '${LINK_SCRIPT_HASH}'; img-src ${img};`;
  const tema = dark ? "color-scheme:dark;color:#e6e7ea;background:#18191c" : "color:#16181d";
  const extra = dark ? "a{color:#9db0ff}blockquote{border-left:2px solid #3a3d44;margin-left:0;padding-left:10px;color:#a9adb6}" : "";
  return `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${csp}"><style>body{font:14px/1.6 system-ui,sans-serif;${tema};margin:8px 2px;overflow-wrap:anywhere}img{max-width:100%;height:auto}${extra}</style>${html}<script>${LINK_SCRIPT_BODY}</script>`;
}

/** Tema gelap aktif: dipilih manual, atau mengikuti sistem. */
function useDark(): boolean {
  const cek = () => {
    const pilih = document.documentElement.getAttribute("data-theme");
    if (pilih === "dark") return true;
    if (pilih === "light") return false;
    return typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches;
  };
  const [dark, setDark] = useState(cek);
  useEffect(() => {
    const obs = new MutationObserver(() => setDark(cek()));
    obs.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    const mq = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: dark)") : null;
    const on = () => setDark(cek());
    mq?.addEventListener?.("change", on);
    return () => { obs.disconnect(); mq?.removeEventListener?.("change", on); };
  }, []);
  return dark;
}

export function MailFrame({ html, allowRemote, onOpenLink }: {
  html: string; allowRemote: boolean; onOpenLink?: (url: string) => void;
}) {
  const frame = useRef<HTMLIFrameElement>(null);
  const dark = useDark() && canDarken(html);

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

  return <iframe ref={frame} title="Isi email" className={`mail-body ${dark ? "dark" : ""}`} sandbox="allow-scripts" srcDoc={buildDoc(html, allowRemote, dark)} />;
}
