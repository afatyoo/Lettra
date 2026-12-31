import { useEffect, useRef, useState } from "react";
import { IconBold, IconItalic, IconLink, IconPhoto, IconSeparatorHorizontal, IconUnderline, IconClearFormatting } from "@tabler/icons-react";
import { t } from "../i18n";
import { linkUrl } from "./composeHelpers";
import { sanitizeSignatureHtml } from "./signatures";

/** Batas ukuran logo setelah diperkecil, supaya kumpulan tanda tangan tetap kecil. */
const LOGO_MAX_WIDTH = 320;
const COLORS = ["#16181d", "#4b5563", "#2563eb", "#0f766e", "#b91c1c", "#a16207"];

/** Perkecil gambar ke lebar maksimal lalu kembalikan data URL PNG/JPEG. */
export async function shrinkImage(file: Blob, maxWidth = LOGO_MAX_WIDTH): Promise<string> {
  const url = URL.createObjectURL(file);
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("gambar tidak terbaca"));
      el.src = url;
    });
    const scale = Math.min(1, maxWidth / img.naturalWidth);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(img.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(img.naturalHeight * scale));
    canvas.getContext("2d")!.drawImage(img, 0, 0, canvas.width, canvas.height);
    const jpeg = file.type === "image/jpeg";
    return canvas.toDataURL(jpeg ? "image/jpeg" : "image/png", 0.88);
  } finally {
    URL.revokeObjectURL(url);
  }
}

export function SignatureEditor({ value, onChange, label = t("Isi tanda tangan berformat"), toolbarLabel = t("Format tanda tangan") }: {
  value: string; onChange: (html: string, text: string) => void; label?: string; toolbarLabel?: string;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [link, setLink] = useState<string | null>(null);
  const [badLink, setBadLink] = useState(false);
  const saved = useRef<Range | null>(null);
  const file = useRef<HTMLInputElement>(null);

  // Isi editor hanya ditimpa saat tanda tangan lain dipilih, bukan setiap ketikan.
  useEffect(() => {
    if (box.current && box.current.innerHTML !== value) box.current.innerHTML = sanitizeSignatureHtml(value);
  }, [value]);

  const emit = () => {
    const el = box.current;
    if (el) onChange(el.innerHTML, el.innerText.trim());
  };
  const cmd = (name: string, arg?: string) => { box.current?.focus(); document.execCommand(name, false, arg); emit(); };
  const keep = () => {
    const s = window.getSelection();
    saved.current = s && s.rangeCount && box.current?.contains(s.anchorNode) ? s.getRangeAt(0).cloneRange() : null;
  };
  const restore = () => {
    if (!saved.current) return;
    const s = window.getSelection();
    s?.removeAllRanges();
    s?.addRange(saved.current);
  };
  const noBlur = (e: React.MouseEvent) => e.preventDefault();

  return (
    <div className="sig-rich">
      <div className="sig-rich-bar" role="toolbar" aria-label={toolbarLabel}>
        <button type="button" className="icon-btn" aria-label={t("Tebal")} onMouseDown={noBlur} onClick={() => cmd("bold")}><IconBold size={16} /></button>
        <button type="button" className="icon-btn" aria-label={t("Miring")} onMouseDown={noBlur} onClick={() => cmd("italic")}><IconItalic size={16} /></button>
        <button type="button" className="icon-btn" aria-label={t("Garis bawah")} onMouseDown={noBlur} onClick={() => cmd("underline")}><IconUnderline size={16} /></button>
        <span className="sig-rich-sep" />
        {COLORS.map((c) => (
          <button key={c} type="button" className="sig-swatch" style={{ background: c }} aria-label={t("Warna {c}", { c })} onMouseDown={noBlur} onClick={() => cmd("foreColor", c)} />
        ))}
        <span className="sig-rich-sep" />
        <button type="button" className="icon-btn" aria-label={t("Tautan")} onMouseDown={noBlur} onClick={() => { keep(); if (saved.current) setLink("https://"); }}><IconLink size={16} /></button>
        <button type="button" className="icon-btn" aria-label={t("Sisipkan gambar")} onMouseDown={noBlur} onClick={() => { keep(); file.current?.click(); }}><IconPhoto size={16} /></button>
        <button type="button" className="icon-btn" aria-label={t("Garis pemisah")} onMouseDown={noBlur} onClick={() => cmd("insertHorizontalRule")}><IconSeparatorHorizontal size={16} /></button>
        <button type="button" className="icon-btn" aria-label={t("Hapus format")} onMouseDown={noBlur} onClick={() => cmd("removeFormat")}><IconClearFormatting size={16} /></button>
        <input ref={file} type="file" accept="image/png,image/jpeg,image/gif,image/webp" hidden onChange={async (e) => {
          const f = e.target.files?.[0];
          e.target.value = "";
          if (!f) return;
          const src = await shrinkImage(f).catch(() => null);
          if (!src) return;
          box.current?.focus();
          restore();
          cmd("insertHTML", `<img data-cid="sig-${Date.now().toString(36)}" src="${src}" alt="">`);
        }} />
      </div>
      {link !== null && (
        <form className="sig-rich-link" onSubmit={(e) => {
          e.preventDefault();
          const typed = link.trim();
          const url = /^tel:\S+$/i.test(typed) ? typed : linkUrl(typed);
          // Isian awal yang tidak diubah berarti batal.
          const empty = !typed || typed === "https://";
          setBadLink(!url && !empty);
          if (!url && !empty) return;
          setLink(null);
          if (!url) return;
          box.current?.focus();
          restore();
          cmd("createLink", url);
        }}>
          <input autoFocus value={link} aria-label={t("Alamat tautan")} onChange={(e) => setLink(e.target.value)} />
          <button type="submit" className="btn-line inline">{t("Sisipkan")}</button>
          <button type="button" className="btn-line inline" onClick={() => { setLink(null); setBadLink(false); }}>{t("Batal")}</button>
          {badLink && <p className="error" role="alert">{t("Alamat tautan ini belum benar.")}</p>}
        </form>
      )}
      <div ref={box} className="sig-rich-box" contentEditable suppressContentEditableWarning role="textbox" aria-multiline="true"
        aria-label={label} onInput={emit}
        onPaste={(e) => {
          // Tempelan dari web atau Word dibersihkan dulu supaya tidak membawa skrip atau gaya liar.
          const html = e.clipboardData.getData("text/html");
          if (!html) return;
          e.preventDefault();
          cmd("insertHTML", sanitizeSignatureHtml(html));
        }} />
    </div>
  );
}
