import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { IconSearch } from "@tabler/icons-react";
import { t } from "../i18n";
import { loadRecent, rank, remember, type Command } from "./commandMatch";
import "./palette.css";

/** Kembalikan fokus dan posisi kursor ke tempat sebelum palet dibuka. */
function focusKeeper(): () => void {
  const el = document.activeElement as HTMLElement | null;
  const sel = window.getSelection();
  // Kolom isi email kehilangan posisi kursornya saat difokus ulang; input biasa tidak.
  const range = el?.closest("[contenteditable]") && sel?.rangeCount ? sel.getRangeAt(0).cloneRange() : null;
  return () => {
    if (!el?.isConnected || el === document.body) return;
    el.focus({ preventScroll: true });
    if (!range) return;
    const now = window.getSelection();
    now?.removeAllRanges();
    now?.addRange(range);
  };
}

export function CommandPalette({ commands, target, onOpen }: {
  /** Dihitung ulang tiap digambar, jadi selalu mengikuti email dan folder terkini. */
  commands: (typed: string) => Command[];
  /** Keterangan sasaran, mis. subjek email yang terbuka. */
  target?: string;
  /** Tutup menu melayang yang bisa menutupi palet. */
  onOpen: () => void;
}) {
  const [open, setOpen] = useState(false);
  const restore = useRef<() => void>(() => {});
  const close = () => { restore.current(); setOpen(false); };

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (!(e.metaKey || e.ctrlKey) || !e.shiftKey || e.altKey || e.key.toLowerCase() !== "p") return;
      // Di Windows tombol yang sama membuka dialog cetak.
      e.preventDefault();
      e.stopPropagation();
      if (e.repeat) return;
      if (open) { close(); return; }
      // Dialog lain bisa berisi isian yang belum disimpan. Bantuan pintasan boleh diganti palet.
      if (document.querySelector('[aria-modal="true"]:not([data-shortcuts])')) return;
      restore.current = focusKeeper();
      onOpen();
      setOpen(true);
    }
    // Fase capture: layar lain boleh menghentikan tombol di kolom isiannya.
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  });

  return open ? <Palette commands={commands} target={target} onClose={close} /> : null;
}

function Palette({ commands, target, onClose }: { commands: (typed: string) => Command[]; target?: string; onClose: () => void }) {
  const [text, setText] = useState("");
  /** Diingat menurut id: daftar bisa berubah saat sinkron, dan Enter tidak boleh mengenai perintah lain. */
  const [activeId, setActiveId] = useState<string | null>(null);
  const [recent] = useState(loadRecent);
  const input = useRef<HTMLInputElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const list = rank(commands(text), text, recent);
  const index = Math.max(0, list.findIndex((c) => c.id === activeId));
  const active = list[index];

  useLayoutEffect(() => { input.current?.focus(); }, []);
  useEffect(() => {
    box.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [active?.id]);

  function run(c: Command | undefined) {
    if (!c) return;
    if (!c.fallback) remember(c.id);
    // Fokus dikembalikan dulu, supaya dialog atau jendela tulis yang dibuka perintah ini bisa mengambilnya.
    onClose();
    c.run();
  }
  function onKeyDown(e: React.KeyboardEvent) {
    // Pintasan aplikasi di belakang palet tidak boleh ikut jalan.
    e.stopPropagation();
    if (e.nativeEvent.isComposing) return;
    const to = e.key === "ArrowDown" ? (index + 1) % list.length
      : e.key === "ArrowUp" ? (index - 1 + list.length) % list.length
      : e.key === "Home" ? 0
      : e.key === "End" ? list.length - 1 : null;
    if (to !== null) { e.preventDefault(); setActiveId(list[to]?.id ?? null); return; }
    if (e.key === "Enter") { e.preventDefault(); if (!e.repeat) run(active); return; }
    if (e.key === "Escape") { e.preventDefault(); onClose(); return; }
    // Hanya kolom ini yang bisa difokus di dalam palet.
    if (e.key === "Tab") e.preventDefault();
  }

  return (
    <div className="overlay palette-overlay" onClick={onClose} onKeyDown={onKeyDown}>
      <div className="palette" role="dialog" aria-modal="true" aria-label={t("Palet perintah")} onClick={(e) => e.stopPropagation()}
        onMouseDown={(e) => { if (e.target !== input.current) e.preventDefault(); }}>
        <div className="palette-field">
          <IconSearch size={16} aria-hidden="true" />
          <input ref={input} role="combobox" aria-expanded="true" aria-controls="palette-list" aria-autocomplete="list" aria-label={t("Cari perintah")}
            aria-activedescendant={active ? `palette-${index}` : undefined} aria-describedby={target ? "palette-target" : undefined}
            autoComplete="off" autoCorrect="off" autoCapitalize="off" spellCheck={false} placeholder={t("Ketik perintah, folder, atau label…")}
            value={text} onChange={(e) => { setText(e.target.value); setActiveId(null); }} />
        </div>
        {target && <p className="palette-target" id="palette-target">{target}</p>}
        <div className="palette-list" id="palette-list" role="listbox" aria-label={t("Perintah")} ref={box}>
          {list.map((c, i) => (
            <div key={c.id} id={`palette-${i}`} role="option" aria-selected={i === index} className="palette-item"
              onMouseMove={() => { if (i !== index) setActiveId(c.id); }} onClick={() => run(c)}>
              <span className="palette-label">{c.label}</span>
              {c.hint && <small>{c.hint}</small>}
              {c.keys && <kbd>{c.keys}</kbd>}
            </div>
          ))}
        </div>
        <p className="palette-count" role="status">{t("{n} perintah", { n: list.length })}</p>
      </div>
    </div>
  );
}
