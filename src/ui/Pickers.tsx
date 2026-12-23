import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent, ReactNode } from "react";
import { IconCheck, IconChevronLeft, IconChevronRight } from "@tabler/icons-react";
import { locale, t } from "../i18n";
import { WEEKDAYS, isSameDay, monthGrid, toDateInput } from "./calendarGrid";
import "./pickers.css";

type Field = HTMLSelectElement | HTMLInputElement;
type Open = { el: Field; kind: "select" | "date" | "time"; keyboard: boolean };

/** Isi nilai seperti pengguna yang mengisinya: React hanya melihat perubahan lewat setter bawaan elemen. */
export function setFieldValue(el: Field, value: string) {
  const proto = el instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, value);
  if (el instanceof HTMLInputElement) el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
}

function kindOf(target: EventTarget | null): Omit<Open, "keyboard"> | null {
  if (!(target instanceof Element)) return null;
  const el = target.closest("select, input[type=date], input[type=time]") as Field | null;
  if (!el || el.disabled) return null;
  if (el instanceof HTMLSelectElement) return el.multiple || el.size > 1 ? null : { el, kind: "select" };
  return el.readOnly ? null : { el, kind: el.type as "date" | "time" };
}

/**
 * Satu gaya untuk semua dropdown, tanggal, dan jam. Elemen aslinya tetap dipakai (label, nilai, pembaca layar);
 * hanya jendela pilihannya yang digambar sendiri. Dipasang sekali di main.tsx.
 */
export function Pickers() {
  const [open, setOpen] = useState<Open | null>(null);
  const current = useRef(open);
  current.current = open;
  const pop = useRef<HTMLDivElement>(null);
  const close = (refocus = true) => {
    const el = current.current?.el;
    setOpen(null);
    if (refocus) el?.focus();
  };

  useEffect(() => {
    const inside = (e: Event) => e.target instanceof Node && !!pop.current?.contains(e.target);
    const show = (found: Omit<Open, "keyboard">, keyboard: boolean) => {
      if (current.current?.el === found.el) { if (found.kind === "select" || keyboard) setOpen(null); return; }
      setOpen({ ...found, keyboard });
    };
    const onDown = (e: MouseEvent) => {
      if (inside(e)) return;
      const found = e.button === 0 ? kindOf(e.target) : null;
      if (current.current && current.current.el !== found?.el) setOpen(null);
      if (found?.kind !== "select") return;
      e.preventDefault();
      found.el.focus();
      show(found, false);
    };
    // Tanggal dan jam tetap bisa diketik; klik hanya menahan jendela bawaan sistem.
    const onClick = (e: MouseEvent) => {
      if (inside(e) || !e.detail) return;
      const found = kindOf(e.target);
      if (!found || found.kind === "select") return;
      e.preventDefault();
      if (current.current?.el !== found.el) show(found, false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (current.current && e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); close(); return; }
      if (inside(e)) return;
      if (current.current && e.key === "Tab") { setOpen(null); return; }
      const found = kindOf(e.target);
      if (!found || e.metaKey || e.ctrlKey) return;
      const opens = found.kind === "select" ? ["ArrowDown", "ArrowUp", " ", "Enter"].includes(e.key) : e.key === " " || (e.altKey && e.key === "ArrowDown");
      if (!opens) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      show(found, true);
    };
    const away = (e: Event) => { if (current.current && !inside(e)) setOpen(null); };
    const gone = () => setOpen(null);
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("click", onClick, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("scroll", away, true);
    window.addEventListener("resize", gone);
    window.addEventListener("blur", gone);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("click", onClick, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("scroll", away, true);
      window.removeEventListener("resize", gone);
      window.removeEventListener("blur", gone);
    };
  }, []);

  if (!open) return null;
  const pick = (value: string) => {
    const { el } = open;
    close();
    if (value !== el.value) setFieldValue(el, value);
  };
  return (
    <Popover key={`${open.kind}`} box={pop} anchor={open.el}>
      {open.kind === "date" ? <DateGrid el={open.el as HTMLInputElement} grab={open.keyboard} onPick={pick} />
        : <Choices el={open.el} grab={open.kind === "select" || open.keyboard} onPick={pick} />}
    </Popover>
  );
}

function Popover({ box, anchor, children }: { box: React.RefObject<HTMLDivElement | null>; anchor: Field; children: ReactNode }) {
  const [pos, setPos] = useState({ left: 0, top: 0, up: false });
  const r = anchor.getBoundingClientRect();
  useLayoutEffect(() => {
    const size = box.current!;
    const up = r.bottom + 4 + size.offsetHeight > window.innerHeight - 8 && r.top > window.innerHeight - r.bottom;
    setPos({
      left: Math.max(8, Math.min(r.left, window.innerWidth - size.offsetWidth - 8)),
      top: Math.max(8, up ? r.top - 4 - size.offsetHeight : Math.min(r.bottom + 4, window.innerHeight - size.offsetHeight - 8)),
      up,
    });
  }, [anchor]);
  return <div ref={box} className={`picker ${pos.up ? "up" : ""}`} style={{ left: pos.left, top: pos.top, minWidth: r.width }}>{children}</div>;
}

const TIMES = Array.from({ length: 48 }, (_, i) => `${String(Math.floor(i / 2)).padStart(2, "0")}:${i % 2 ? "30" : "00"}`);

function Choices({ el, grab, onPick }: { el: Field; grab: boolean; onPick: (value: string) => void }) {
  const items = el instanceof HTMLSelectElement
    ? [...el.options].map((o) => ({ value: o.value, text: o.text, disabled: o.disabled }))
    : TIMES.map((v) => ({ value: v, text: new Date(`2026-01-01T${v}:00`).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" }), disabled: false }));
  const chosen = items.findIndex((o) => o.value === el.value);
  // Jam di luar kelipatan 30 menit: mulai dari pilihan terdekat sebelumnya.
  const near = el instanceof HTMLSelectElement ? 0 : Math.max(0, items.filter((o) => o.value <= (el.value || "09:00")).length - 1);
  const [at, setAt] = useState(chosen >= 0 ? chosen : near);
  const list = useRef<HTMLDivElement>(null);
  const typed = useRef({ text: "", when: 0 });
  useEffect(() => { if (grab) list.current?.focus({ preventScroll: true }); }, [grab]);
  useLayoutEffect(() => { list.current?.children[at]?.scrollIntoView?.({ block: "nearest" }); }, [at]);

  function step(from: number, by: number) {
    for (let i = from + by; i >= 0 && i < items.length; i += by) if (!items[i].disabled) { setAt(i); return; }
  }
  function onKey(e: ReactKeyboardEvent) {
    e.stopPropagation();
    if (e.key === "ArrowDown") step(at, 1);
    else if (e.key === "ArrowUp") step(at, -1);
    else if (e.key === "Home") step(-1, 1);
    else if (e.key === "End") step(items.length, -1);
    else if (e.key === "Enter" || e.key === "Tab" || (e.key === " " && !typed.current.text)) { if (items[at] && !items[at].disabled) onPick(items[at].value); }
    else if (e.key.length === 1 && !e.metaKey && !e.ctrlKey) {
      const now = Date.now();
      typed.current = { text: (now - typed.current.when > 700 ? "" : typed.current.text) + e.key.toLowerCase(), when: now };
      const hit = items.findIndex((o) => !o.disabled && o.text.toLowerCase().startsWith(typed.current.text));
      if (hit >= 0) setAt(hit);
    } else return;
    e.preventDefault();
  }
  return (
    <div ref={list} className="picker-list" role="listbox" tabIndex={-1} aria-label={el.getAttribute("aria-label") ?? el.labels?.[0]?.textContent ?? undefined}
      aria-activedescendant={`picker-${at}`} onKeyDown={onKey}>
      {items.map((o, i) => (
        <div key={`${i}-${o.value}`} id={`picker-${i}`} role="option" aria-selected={i === chosen} aria-disabled={o.disabled || undefined} className={i === at ? "at" : ""}
          onMouseMove={() => { if (!o.disabled && i !== at) setAt(i); }} onMouseDown={(e) => e.preventDefault()} onClick={() => { if (!o.disabled) onPick(o.value); }}>
          <span>{o.text}</span>{i === chosen && <IconCheck size={14} />}
        </div>
      ))}
    </div>
  );
}

const parse = (v: string) => (/^\d{4}-\d{2}-\d{2}$/.test(v) ? new Date(`${v}T00:00:00`) : null);

function DateGrid({ el, grab, onPick }: { el: HTMLInputElement; grab: boolean; onPick: (value: string) => void }) {
  const today = new Date();
  const [value, setValue] = useState(() => parse(el.value));
  const [at, setAt] = useState(() => parse(el.value) ?? today);
  const grid = useRef<HTMLDivElement>(null);
  useEffect(() => { if (grab) grid.current?.focus({ preventScroll: true }); }, [grab]);
  // Tanggal yang diketik di kolomnya langsung diikuti kalender.
  useEffect(() => {
    const follow = () => { const d = parse(el.value); setValue(d); if (d && d.getFullYear() > 1900) setAt(d); };
    el.addEventListener("input", follow);
    return () => el.removeEventListener("input", follow);
  }, [el]);

  const days = (n: number) => setAt((d) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + n));
  const months = (n: number) => setAt((d) => new Date(d.getFullYear(), d.getMonth() + n, Math.min(d.getDate(), new Date(d.getFullYear(), d.getMonth() + n + 1, 0).getDate())));
  function onKey(e: ReactKeyboardEvent) {
    e.stopPropagation();
    if (e.target !== grid.current) return;
    if (e.key === "ArrowLeft") days(-1);
    else if (e.key === "ArrowRight") days(1);
    else if (e.key === "ArrowUp") days(-7);
    else if (e.key === "ArrowDown") days(7);
    else if (e.key === "PageUp") months(-1);
    else if (e.key === "PageDown") months(1);
    else if (e.key === "Enter" || e.key === " ") onPick(toDateInput(at));
    else return;
    e.preventDefault();
  }
  const hold = (e: React.MouseEvent) => e.preventDefault();
  return (
    <div className="picker-date" role="dialog" aria-label={t("Pilih tanggal")} onKeyDown={onKey} onMouseDown={hold}>
      <div className="picker-head">
        <b>{at.toLocaleDateString(locale(), { month: "long", year: "numeric" })}</b>
        <button type="button" className="icon-btn" aria-label={t("Bulan sebelumnya")} onClick={() => months(-1)}><IconChevronLeft size={16} /></button>
        <button type="button" className="icon-btn" aria-label={t("Bulan berikutnya")} onClick={() => months(1)}><IconChevronRight size={16} /></button>
      </div>
      <div className="picker-week" aria-hidden="true">{WEEKDAYS.map((d) => <span key={d}>{t(d)}</span>)}</div>
      <div ref={grid} className="picker-days" tabIndex={-1} aria-activedescendant={`picker-day-${toDateInput(at)}`}>
        {monthGrid(at.getFullYear(), at.getMonth()).map((d) => (
          <button type="button" key={toDateInput(d)} id={`picker-day-${toDateInput(d)}`} tabIndex={-1} aria-pressed={!!value && isSameDay(d, value)}
            aria-label={d.toLocaleDateString(locale(), { day: "numeric", month: "long", year: "numeric" })}
            className={`${d.getMonth() !== at.getMonth() ? "out" : ""} ${isSameDay(d, today) ? "today" : ""} ${isSameDay(d, at) ? "at" : ""}`}
            onClick={() => onPick(toDateInput(d))}>{d.getDate()}</button>
        ))}
      </div>
      <div className="picker-foot">
        <button type="button" className="link" onClick={() => onPick(toDateInput(today))}>{t("Hari ini")}</button>
        {!el.required && el.value && <button type="button" className="link" onClick={() => onPick("")}>{t("Hapus tanggal")}</button>}
      </div>
    </div>
  );
}
