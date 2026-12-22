import { useEffect, useMemo, useRef, useState } from "react";
import type { Occurrence } from "../data/backend";
import { floorHalfHour, isSameDay, layoutDay, WEEKDAYS } from "./calendarGrid";
import { locale, t } from "../i18n";

export const HOUR_PX = 48;
const PX_PER_MIN = HOUR_PX / 60;

function jam(d: Date): string {
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

/** Grid jam untuk satu minggu (7 kolom) atau satu hari (1 kolom). */
export function WeekView({ days, events, onOpen, onSlot, taskCells, slide = "" }: {
  days: Date[];
  /** Baris tugas per hari, sejajar dengan `days`; tampil di baris sepanjang hari. */
  taskCells?: React.ReactNode[];
  /** Arah masuk kolom saat periode berganti: next, prev, atau fade. Kolom memakai tanggal sebagai key, jadi gulir tidak ikut diulang. */
  slide?: string;
  events: Occurrence[];
  onOpen: (o: Occurrence) => void;
  onSlot: (start: Date) => void;
}) {
  const [now, setNow] = useState(() => new Date());
  const body = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), 60000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    if (body.current) body.current.scrollTop = 7 * HOUR_PX;
  }, [days.length]);

  const columns = useMemo(() => days.map((d) => ({ day: d, ...layoutDay(events, d) })), [days, events]);
  const hasAllDay = columns.some((c) => c.allDay.length > 0) || !!taskCells?.some(Boolean);

  function slot(day: Date, e: React.MouseEvent<HTMLDivElement>) {
    const rect = e.currentTarget.getBoundingClientRect();
    const minutes = Math.max(0, Math.min(1439, (e.clientY - rect.top) / PX_PER_MIN));
    const at = new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, Math.floor(minutes));
    onSlot(floorHalfHour(at));
  }

  return (
    <div className={`week ${days.length === 1 ? "week-day" : ""}`} style={{ "--week-cols": days.length } as React.CSSProperties}>
      <div className="week-head">
        <span />
        {days.map((d) => (
          <span key={d.toISOString()} className={`cal-slide ${slide} ${isSameDay(d, now) ? "hari-ini" : ""}`}>
            {t(WEEKDAYS[(d.getDay() + 6) % 7])} <b>{d.getDate()}</b>
          </span>
        ))}
      </div>
      {hasAllDay && (
        <div className="week-allday" aria-label={t("Sepanjang hari")}>
          <span className="week-gutter-label">{t("Sehari")}</span>
          {columns.map((c, i) => (
            <div key={c.day.toISOString()} className={`week-allday-cell cal-slide ${slide}`}>
              {taskCells?.[i]}
              {c.allDay.map((o) => (
                <button key={`${o.eventId}-${o.localStart}`} className="week-chip" onClick={() => onOpen(o)}
                  style={{ borderLeftColor: o.color ?? "var(--accent)", "--ev": o.color ?? "var(--accent)" } as React.CSSProperties}>{o.title}</button>
              ))}
            </div>
          ))}
        </div>
      )}
      <div className="week-body" ref={body}>
        <div className="week-gutter">
          {Array.from({ length: 24 }, (_, h) => (
            <span key={h} style={{ height: HOUR_PX }}>{h === 0 ? "" : `${String(h).padStart(2, "0")}:00`}</span>
          ))}
        </div>
        {columns.map((c) => (
          <div key={c.day.toISOString()} role="gridcell" aria-label={c.day.toLocaleDateString(locale(), { weekday: "long", day: "numeric", month: "long" })}
            className={`week-col cal-slide ${slide} ${isSameDay(c.day, now) ? "hari-ini" : ""}`} style={{ height: 24 * HOUR_PX }}
            onClick={(e) => slot(c.day, e)}>
            {c.timed.map((p) => (
              <button key={`${p.item.eventId}-${p.item.localStart}`} className={`week-event ${p.height < 45 ? "pendek" : ""}`}
                style={{
                  top: p.top * PX_PER_MIN, height: p.height * PX_PER_MIN - 2,
                  left: `calc(${(p.column / p.columns) * 100}% + 2px)`, width: `calc(${100 / p.columns}% - 4px)`,
                  borderLeftColor: p.item.color ?? "var(--accent)", "--ev": p.item.color ?? "var(--accent)",
                } as React.CSSProperties}
                onClick={(e) => { e.stopPropagation(); onOpen(p.item); }}>
                <b>{p.item.title}</b>
                <small>{jam(new Date(p.item.startUtc))}</small>
              </button>
            ))}
            {isSameDay(c.day, now) && (
              <span className="week-now" aria-hidden="true" style={{ top: (now.getHours() * 60 + now.getMinutes()) * PX_PER_MIN }} />
            )}
          </div>
        ))}
      </div>
    </div>
  );
}
