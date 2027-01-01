import { useEffect, useRef, useState } from "react";

/// Tautan di dalam iframe tidak boleh menavigasi iframe-nya (isi email bisa tertimpa
/// halaman web). Klik ditahan, lalu URL dikirim ke induk lewat postMessage. Tinggi isi juga dilaporkan
/// supaya email tampil utuh tanpa gulir di dalam gulir; jumlah laporannya dibatasi agar tidak berputar terus.
/// Pintasan palet perintah juga diteruskan, karena tombol yang ditekan di dalam iframe tidak sampai ke induk.
export const LINK_SCRIPT_BODY = `document.addEventListener("click",function(e){var t=e.target;var a=t&&t.closest?t.closest("a[href]"):null;if(!a)return;e.preventDefault();parent.postMessage({lettra:"link",href:a.getAttribute("href")||"",text:(a.textContent||"").slice(0,200)},"*");});(function(){var n=0,p=0;function h(){var b=document.body;if(!b)return;var v=Math.ceil(b.getBoundingClientRect().height)+16;if(Math.abs(v-p)<2||n>40)return;p=v;n++;parent.postMessage({lettra:"height",height:v},"*");}addEventListener("load",h);if(window.ResizeObserver)new ResizeObserver(h).observe(document.body);h();})();addEventListener("keydown",function(e){if(!(e.metaKey||e.ctrlKey)||!e.shiftKey||e.altKey||e.key.toLowerCase()!=="p")return;e.preventDefault();if(!e.repeat)parent.postMessage({lettra:"palette"},"*");},true);`;

/// Hash SHA-256 dari LINK_SCRIPT_BODY. CSP hanya mengizinkan skrip ini, jadi skrip atau
/// event handler lain yang lolos dari sanitasi tidak bisa jalan. Test memeriksa kecocokannya;
/// kalau LINK_SCRIPT_BODY diubah, hitung ulang hash-nya.
const LINK_SCRIPT_HASH = "sha256-GDWnelNQPZttG+4/jMoxoauQpWagby0uHajkeLVwmmc=";

/// Email tanpa warna atau tata letak sendiri (teks biasa, atau HTML sederhana) aman digelapkan.
/// Email HTML yang mengatur warna, latar, atau tabel tetap di latar putih supaya tidak rusak.
export function canDarken(html: string): boolean {
  // Pembungkus teks biasa buatan Lettra sendiri bukan gaya dari pengirim.
  if (html.startsWith('<div style="white-space:pre-wrap;font-family:system-ui">')) html = html.slice(56);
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
  html: string; allowRemote: boolean; onOpenLink?: (url: string, text: string) => void;
}) {
  const frame = useRef<HTMLIFrameElement>(null);
  const dark = useDark() && canDarken(html);
  const [height, setHeight] = useState<number | null>(null);
  // Sebelum isinya jadi, iframe digambar putih oleh WebKit dan menyilaukan di tema gelap.
  const [shown, setShown] = useState<string | null>(null);

  useEffect(() => {
    function onMessage(e: MessageEvent) {
      // Iframe email berorigin opaque, jadi origin tidak bisa dipakai. Identitas jendelanya bisa:
      // hanya pesan dari iframe ini yang diproses.
      if (!frame.current || e.source !== frame.current.contentWindow) return;
      const data = e.data as { lettra?: string; href?: unknown; text?: unknown; height?: unknown } | null;
      if (!data || typeof data !== "object") return;
      if (data.lettra === "height" && typeof data.height === "number" && Number.isFinite(data.height)) {
        setHeight(Math.min(Math.max(Math.ceil(data.height), 40), 30000));
        setShown(html);
        return;
      }
      if (data.lettra === "palette") {
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "p", ctrlKey: true, shiftKey: true }));
        return;
      }
      if (data.lettra !== "link" || typeof data.href !== "string") return;
      const url = data.href.trim();
      if (/^(https?:|mailto:)/i.test(url)) onOpenLink?.(url, typeof data.text === "string" ? data.text : "");
    }
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [onOpenLink, html]);

  return <iframe ref={frame} title="Isi email" className={`mail-body ${dark ? "dark" : ""}`} sandbox="allow-scripts" onLoad={() => setShown(html)}
    style={{ ...(height === null ? {} : { flex: "none", height }), visibility: shown === html ? undefined : "hidden" }} srcDoc={buildDoc(html, allowRemote, dark)} />;
}
