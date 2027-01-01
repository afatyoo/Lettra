import { useEffect, useRef, useState } from "react";

export type MenuItem = { id: string; label: string; onSelect?: () => void; danger?: boolean } | { id: string; separator: true };

export function ContextMenu({ x, y, items, onClose }: {
  x: number;
  y: number;
  items: MenuItem[];
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: x, top: y });
  const [focus, setFocus] = useState(0);
  const inside = () => [...(ref.current?.querySelectorAll<HTMLElement>("[role=menuitem]") ?? [])];
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    inside()[0]?.focus({ preventScroll: true });
    // Dialog yang dibuka dari menu sudah memegang fokusnya sendiri.
    return () => { if (document.activeElement === document.body && before?.isConnected) before.focus({ preventScroll: true }); };
  }, []);

  const aksi = items.filter((i) => !("separator" in i));

  useEffect(() => {
    // Geser supaya tetap di dalam layar.
    const el = ref.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    setPos({
      left: Math.min(x, window.innerWidth - rect.width - 8),
      top: Math.min(y, window.innerHeight - rect.height - 8),
    });
  }, [x, y]);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") { e.preventDefault(); onClose(); return; }
      if (e.key === "ArrowDown") { e.preventDefault(); inside()[(focus + 1) % aksi.length]?.focus(); return; }
      if (e.key === "ArrowUp") { e.preventDefault(); inside()[(focus - 1 + aksi.length) % aksi.length]?.focus(); return; }
      if (e.key === "Enter") {
        const item = aksi[focus];
        if (item && "onSelect" in item && item.onSelect) { e.preventDefault(); item.onSelect(); onClose(); }
      }
    }
    function onDown(e: MouseEvent) {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose();
    }
    // Menu yang panjang bisa digulir sendiri.
    const onScroll = (e: Event) => { if (!(e.target instanceof Node && ref.current?.contains(e.target))) onClose(); };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mousedown", onDown);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [aksi, focus, onClose]);

  return (
    <div ref={ref} className="context-menu" role="menu" tabIndex={-1} style={{ left: pos.left, top: pos.top }}>
      {items.map((item) => {
        if ("separator" in item) return <div key={item.id} className="context-sep" role="separator" />;
        const index = aksi.indexOf(item);
        return (
          <button key={item.id} role="menuitem" className={`context-item ${item.danger ? "danger" : ""} ${index === focus ? "focus" : ""}`}
            onFocus={() => setFocus(index)}
            onMouseEnter={(e) => e.currentTarget.focus({ preventScroll: true })}
            onClick={() => { item.onSelect?.(); onClose(); }}>
            {item.label}
          </button>
        );
      })}
    </div>
  );
}
