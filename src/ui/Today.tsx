import { useEffect, useState } from "react";
import type { ReactNode } from "react";
import { IconCalendar, IconMail, IconSquareCheck } from "@tabler/icons-react";
import type { Backend, Email, Occurrence } from "../data/backend";
import type { Task } from "../data/pim";
import { locale, t } from "../i18n";
import { dayRangeUtc } from "./calendarGrid";
import { shortTime } from "./format";
import { compareTasks, dayText, isOverdue, tasksIn, timePart } from "./taskLists";
import "./today.css";

const MAX = 4;

/** Ringkasan hari ini, mengisi panel kanan selama belum ada yang dipilih. */
export function Today({ backend, hint, refresh, inbox, unread, calendar, tasks: withTasks = true, onEmail, onEvent, onTask }: {
  backend: Backend;
  hint: string;
  /** Berubah setiap kali data berubah. */
  refresh: unknown;
  inbox?: string;
  unread: number;
  calendar: boolean;
  /** false di layar Tugas: daftarnya sudah tampil di sebelahnya. */
  tasks?: boolean;
  onEmail: (m: Email) => void;
  onEvent: (o: Occurrence) => void;
  onTask: (uid: string) => void;
}) {
  const [mails, setMails] = useState<Email[] | null>(null);
  const [events, setEvents] = useState<Occurrence[] | null>(null);
  const [tasks, setTasks] = useState<Task[] | null>(null);
  const [now, setNow] = useState(() => new Date());

  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 60_000);
    return () => clearInterval(timer);
  }, []);
  const day = dayText(now);

  useEffect(() => {
    let live = true;
    // Bagian yang gagal dimuat cukup tidak ditampilkan: ini hanya ringkasan.
    const load = <T,>(ask: () => Promise<T>, set: (v: T) => void) => { Promise.resolve().then(ask).then((v) => { if (live) set(v); }).catch(() => {}); };
    if (inbox) load(() => backend.snapshot({ mailbox: inbox }), (s) => setMails(s.emails.filter((m) => m.unread)));
    if (calendar) {
      const { from, to } = dayRangeUtc(new Date());
      load(() => backend.calendarRange(from, to), (list) => setEvents([...list].sort((a, b) => Number(b.allDay) - Number(a.allDay) || a.startUtc.localeCompare(b.startUtc))));
    }
    if (withTasks) load(() => backend.tasks(), setTasks);
    return () => { live = false; };
  }, [backend, refresh, inbox, calendar, withTasks, day]);

  const due = tasks && tasksIn(tasks, { kind: "today" }, now).open.sort(compareTasks);
  const clock = (iso: string) => new Date(iso).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" });
  const block = (icon: ReactNode, title: string, count: number, empty: string, rows: ReactNode[]) => (
    <section className="today-block" aria-label={title}>
      <h3>{icon}<span>{title}</span>{count > 0 && <em>{count}</em>}</h3>
      {rows.length ? rows.slice(0, MAX) : <p>{empty}</p>}
      {count > Math.min(rows.length, MAX) && rows.length > 0 && <p>{t("+{n} lagi", { n: count - Math.min(rows.length, MAX) })}</p>}
    </section>
  );

  return (
    <div className="today-panel">
      <div className="today-inner">
        <h2>{now.toLocaleDateString(locale(), { weekday: "long", day: "numeric", month: "long" })}</h2>
        <p className="today-hint">{hint}</p>
        {inbox && mails && block(<IconMail size={16} />, t("Email belum dibaca"), Math.max(unread, mails.length), t("Semua email sudah dibaca."), mails.map((m) => (
          <button key={m.id} onClick={() => onEmail(m)}><b>{m.subject || t("(tanpa subjek)")}</b><span>{m.fromName || m.fromEmail}</span><time>{shortTime(m.receivedAt)}</time></button>
        )))}
        {calendar && events && block(<IconCalendar size={16} />, t("Acara hari ini"), events.length, t("Tidak ada acara."), events.map((o) => (
          <button key={`${o.eventId}-${o.localStart}`} className={!o.allDay && new Date(o.endUtc) < now ? "past" : ""} onClick={() => onEvent(o)}>
            <b>{o.title}</b><time>{o.allDay ? t("Sepanjang hari") : `${clock(o.startUtc)}–${clock(o.endUtc)}`}</time>
          </button>
        )))}
        {withTasks && due && block(<IconSquareCheck size={16} />, t("Tugas hari ini"), due.length, t("Tidak ada tugas hari ini."), due.map((x) => (
          <button key={x.uid} onClick={() => onTask(x.uid)}>
            <b>{x.title.trim() || t("(tanpa judul)")}</b>
            {isOverdue(x, now) ? <time className="late">{t("Terlambat")}</time> : <time>{timePart(x.due)}</time>}
          </button>
        )))}
      </div>
    </div>
  );
}
