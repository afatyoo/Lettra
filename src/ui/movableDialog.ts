import { useEffect, useRef, useState } from "react";
import type { CSSProperties, MouseEvent as ReactMouseEvent, PointerEvent as ReactPointerEvent } from "react";

/** Letak dan ukuran jendela dialog dalam piksel, dihitung dari sudut kiri atas aplikasi. */
export interface Box { x: number; y: number; w: number; h: number }
/** Sisi yang ditarik (n, s, e, w, atau gabungannya), atau "move" untuk menggeser. */
export type Edge = "move" | "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
export const EDGES: Exclude<Edge, "move">[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

const MIN_W = 560, MIN_H = 360, GAP = 8;
/** Di bawah lebar ini dialog memakai tata letak satu kolom dan tidak bisa digeser. */
const NARROW = 640;
/** Tinggi bagian atas dialog yang bisa dipegang untuk menggeser. */
const GRIP = 52;
const CONTROL = "button, input, select, textarea, a, label, [contenteditable=true]";

const between = (v: number, min: number, max: number) => Math.min(Math.max(v, min), Math.max(min, max));

/** Dialog selalu utuh di dalam jendela aplikasi, supaya tombol tutupnya tidak bisa hilang. */
export function fit(b: Box, vw: number, vh: number): Box {
  const w = between(b.w, Math.min(MIN_W, vw - 2 * GAP), vw - 2 * GAP);
  const h = between(b.h, Math.min(MIN_H, vh - 2 * GAP), vh - 2 * GAP);
  return { x: between(b.x, GAP, vw - w - GAP), y: between(b.y, GAP, vh - h - GAP), w, h };
}

/** Kotak baru setelah penunjuk bergerak sejauh dx, dy. Sisi yang tidak ditarik tetap di tempatnya. */
export function drag(b: Box, edge: Edge, dx: number, dy: number, vw: number, vh: number): Box {
  if (edge === "move") return fit({ ...b, x: b.x + dx, y: b.y + dy }, vw, vh);
  let { x, y, w, h } = b;
  const right = b.x + b.w, bottom = b.y + b.h;
  if (edge.includes("e")) w = between(b.w + dx, MIN_W, vw - GAP - b.x);
  if (edge.includes("s")) h = between(b.h + dy, MIN_H, vh - GAP - b.y);
  if (edge.includes("w")) { w = between(b.w - dx, MIN_W, right - GAP); x = right - w; }
  if (edge.includes("n")) { h = between(b.h - dy, MIN_H, bottom - GAP); y = bottom - h; }
  return fit({ x, y, w, h }, vw, vh);
}

function load(key: string): Box | null {
  try {
    const v = JSON.parse(localStorage.getItem(key) ?? "null") as Partial<Box> | null;
    return v && [v.x, v.y, v.w, v.h].every(Number.isFinite) ? (v as Box) : null;
  } catch { return null; }
}

function store(key: string, b: Box | null) {
  try {
    if (b) localStorage.setItem(key, JSON.stringify(b));
    else localStorage.removeItem(key);
  } catch { /* penyimpanan tidak tersedia */ }
}

/** Dialog yang bisa digeser lewat bagian atasnya dan ditarik tepinya. Klik dua kali mengembalikannya ke tengah. */
export function useMovableDialog(key: string) {
  const [box, setBox] = useState<Box | null>(() => load(key));
  const [view, setView] = useState(() => ({ w: window.innerWidth, h: window.innerHeight }));
  const stop = useRef<(() => void) | null>(null);

  useEffect(() => {
    const onResize = () => setView({ w: window.innerWidth, h: window.innerHeight });
    window.addEventListener("resize", onResize);
    return () => { window.removeEventListener("resize", onResize); stop.current?.(); };
  }, []);

  function start(e: ReactPointerEvent<HTMLElement>, edge: Edge) {
    const dialog = e.currentTarget.closest<HTMLElement>("[role=dialog]");
    if (!dialog || e.button !== 0 || window.innerWidth <= NARROW) return;
    e.preventDefault();
    dialog.focus({ preventScroll: true });
    stop.current?.();
    const r = dialog.getBoundingClientRect();
    const from: Box = { x: r.left, y: r.top, w: r.width, h: r.height };
    const { clientX, clientY, pointerId } = e;
    let last: Box | null = null;
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      const dx = ev.clientX - clientX, dy = ev.clientY - clientY;
      // Klik yang sedikit goyang bukan geseran.
      if (!last && Math.abs(dx) + Math.abs(dy) < 3) return;
      last = drag(from, edge, dx, dy, window.innerWidth, window.innerHeight);
      setBox(last);
    };
    const end = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", end);
      window.removeEventListener("pointercancel", end);
      document.body.classList.remove("resizing");
      document.body.style.cursor = "";
      stop.current = null;
      if (last) store(key, last);
    };
    stop.current = end;
    document.body.classList.add("resizing");
    document.body.style.cursor = edge === "move" ? "grabbing" : `${edge}-resize`;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", end);
    window.addEventListener("pointercancel", end);
  }

  /** Hanya bagian atas yang kosong atau berisi judul; bilah gulir dan kontrol tetap berfungsi biasa. */
  function onGrip(e: { target: EventTarget; clientX: number; clientY: number; currentTarget: HTMLElement }) {
    const el = e.target as HTMLElement;
    const r = el.getBoundingClientRect();
    const scrollbar = el.scrollHeight > el.clientHeight && e.clientX > r.left + el.clientLeft + el.clientWidth;
    return !el.closest(CONTROL) && !scrollbar && e.clientY - e.currentTarget.getBoundingClientRect().top <= GRIP;
  }

  const shown = box && view.w > NARROW ? fit(box, view.w, view.h) : null;
  const style: CSSProperties | undefined = shown ? { position: "fixed", left: shown.x, top: shown.y, width: shown.w, height: shown.h } : undefined;
  return {
    style,
    startResize: start,
    onPointerDown: (e: ReactPointerEvent<HTMLElement>) => { if (onGrip(e)) start(e, "move"); },
    onDoubleClick: (e: ReactMouseEvent<HTMLElement>) => { if (onGrip(e)) { setBox(null); store(key, null); } },
  };
}
