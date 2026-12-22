import { useState } from "react";
import { IconAlignLeft } from "@tabler/icons-react";
import type { Backend } from "../data/backend";
import { assessLink } from "./linkSafety";
import { htmlToText } from "./noteEditor";
import { t } from "../i18n";

/** Google dan Outlook sering mengirim isi acara sebagai HTML. Yang ditampilkan selalu teks, tidak pernah HTML mentah. */
export function eventText(description: string): string {
  if (!/<\/?(html|body|p|div|br|a|span|ul|ol|li|table|b|strong)\b[^>]*>/i.test(description)) return description.trim();
  const doc = new DOMParser().parseFromString(description, "text/html");
  // Alamat di balik teks seperti "klik di sini" ikut ditulis, supaya tidak hilang.
  doc.querySelectorAll("a[href]").forEach((a) => {
    const href = a.getAttribute("href") ?? "";
    if (/^https?:/i.test(href) && !(a.textContent ?? "").includes(href)) a.append(` ${href} `);
  });
  return htmlToText(doc.body.innerHTML);
}

/** Potong teks menjadi bagian biasa dan alamat web. Tanda baca penutup kalimat bukan bagian alamat. */
export function splitLinks(text: string): { text: string; link: boolean }[] {
  const out: { text: string; link: boolean }[] = [];
  let at = 0;
  for (const m of text.matchAll(/https?:\/\/[^\s<>"]+/gi)) {
    let url = m[0].replace(/[.,;:!?'\]}]+$/, "");
    if (url.endsWith(")") && !url.includes("(")) url = url.slice(0, -1);
    if (m.index > at) out.push({ text: text.slice(at, m.index), link: false });
    out.push({ text: url, link: true });
    at = m.index + url.length;
  }
  if (at < text.length) out.push({ text: text.slice(at), link: false });
  return out;
}

/** Isi acara di jendela rincian: baris baru dipertahankan, tautan bisa dibuka. */
export function EventNotes({ backend, description }: { backend: Backend; description: string }) {
  const [ask, setAsk] = useState<string | null>(null);
  const [error, setError] = useState("");
  const text = eventText(description);
  if (!text) return null;

  function open(url: string) {
    setAsk(null);
    setError("");
    backend.openLink(url).catch((e) => setError(String(e)));
  }

  return (
    <div className="cal-notes">
      <IconAlignLeft size={14} aria-hidden="true" />
      <div className="cal-notes-text" role="group" aria-label={t("Deskripsi")} tabIndex={0}>
        {splitLinks(text).map((part, i) => (part.link
          ? <button key={i} type="button" className="link" onClick={() => (assessLink("", part.text).level === "warn" ? setAsk(part.text) : open(part.text))}>{part.text}</button>
          : part.text))}
      </div>
      {ask && (
        <div className="confirm-row">
          <p className="note">{t("Tautan ini mencurigakan. Tetap buka?")}{" "}{ask}</p>
          <button className="btn-line danger" onClick={() => open(ask)}>{t("Ya, buka")}</button>
          <button className="btn-line" onClick={() => setAsk(null)}>{t("Batal")}</button>
        </div>
      )}
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  );
}
