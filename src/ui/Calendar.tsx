import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { IconCalendar, IconChevronLeft, IconChevronRight, IconClock, IconFileImport, IconMapPin, IconPlus, IconTrash, IconUsers } from "@tabler/icons-react";
import type { Backend, Calendar as Kalender, CalendarEvent, EventInput, Occurrence } from "../data/backend";
import {
  dayRangeUtc, daysOf, formatMonthTitle, isSameDay, minutesToDuration, monthGrid, monthRangeUtc, toDateInput, toTimeInput, weekDays, weekRangeUtc, WEEKDAYS,
} from "./calendarGrid";
import { addDuration, countEditable, dateMoveBlocked, CUSTOM, customText, repeatChoice, repeatCountText, repeatInput, seriesOf, type Series } from "./repeat";
import { ConfirmDialog } from "./ConfirmDialog";
import { WeekView } from "./WeekView";
import { STATUS_TEXT } from "./Invitation";
import { locale, t } from "../i18n";
import type { Task } from "../data/pim";
import { tasksByDay } from "./calendarTasks";
import { EventNotes } from "./EventNotes";
import "./calendar.css";

const TASKS_KEY = "lettra.calendarTasks";

function bacaTampilTugas(): boolean {
  try { return localStorage.getItem(TASKS_KEY) !== "off"; } catch { return true; }
}

/** Satu tugas di kalender: kotak centang ringkas, beda dari acara. */
function TaskChip({ task, onToggle, onOpen }: { task: Task; onToggle: (done: boolean) => void; onOpen: () => void }) {
  const done = task.status === "done";
  const title = task.title.trim() || t("(tanpa judul)");
  return (
    <span className={`cal-task ${done ? "done" : ""}`} onClick={(e) => e.stopPropagation()}>
      <input type="checkbox" checked={done} aria-label={t("Selesaikan {name}", { name: title })} onChange={(e) => onToggle(e.target.checked)} />
      <button className="cal-task-title" title={title} onClick={onOpen}>{task.due?.length && task.due.length > 10 ? `${task.due.slice(11, 16)} ` : ""}{title}</button>
    </span>
  );
}

/** Permintaan dari layar email: lompat ke tanggal, atau buka form acara yang sudah terisi. */
export type CalendarRequest = { seq: number; date?: string; draft?: { title: string; description: string } };

type View = "month" | "week" | "day";
/** Arah pindah periode, untuk animasi. Kosong saat pertama dibuka. */
type Slide = "" | "next" | "prev" | "fade";
const VIEW_KEY = "lettra.calendarView";
const VIEWS: { value: View; text: string }[] = [
  { value: "month", text: "Bulan" },
  { value: "week", text: "Minggu" },
  { value: "day", text: "Hari" },
];

type FormState = {
  id: string | null;
  title: string;
  allDay: boolean;
  startDate: string;
  startTime: string;
  /** Hari terakhir, termasuk hari itu. Di server, akhir acara sepanjang hari adalah hari sesudahnya. */
  endDate: string;
  endTime: string;
  /** Awal terakhir yang utuh, selama isian mulai sedang diketik. */
  startWas?: string;
  location: string;
  description: string;
  repeat: string;
  repeatCount: string;
  calendarId: string;
  timeZone: string;
  attendees: string;
  /** Peserta hanya boleh diubah pada acara buatan sendiri. */
  canEditAttendees: boolean;
  alert: string;
  /** Pengulangan saat form dibuka; null untuk acara baru. */
  series: Series | null;
  /** Satu kejadian dari seri: pengulangan dan kalendernya tidak bisa diubah dari sini. */
  seriesPart: boolean;
  /** Rapat buatan sendiri: pesertanya dikabari bila jam atau tempat berubah. */
  own: boolean;
  /** Seluruh seri di Exchange, dibuka lewat salah satu kejadiannya: tanpa jam, tanggal, dan peserta. */
  wholeSeries: boolean;
  /** Isi asli saat form dibuka; null untuk acara baru. `loaded` null: cache lama, tidak diketahui. */
  original: { title: string; description: string; location: string; timeZone: string; floatingDay: boolean; calendarId: string; loaded: boolean | null; alert: string; attendees: { email: string; optional: boolean }[] | null; attendeesMissing: boolean; when: string } | null;
};

const REPEAT_OPTIONS: { value: string; text: string }[] = [
  { value: "none", text: "Tidak berulang" },
  { value: "daily", text: "Setiap hari" },
  { value: "weekly", text: "Setiap minggu" },
  { value: "monthly", text: "Setiap bulan" },
  { value: "yearly", text: "Setiap tahun" },
];

export const ALERT_OPTIONS: { value: string; text: string }[] = [
  { value: "", text: "Tidak ada" },
  { value: "0", text: "Saat mulai" },
  { value: "5", text: "5 menit" },
  { value: "10", text: "10 menit" },
  { value: "15", text: "15 menit" },
  { value: "30", text: "30 menit" },
  { value: "60", text: "1 jam" },
  { value: "1440", text: "1 hari sebelumnya" },
];

function hhmm(d: Date): string {
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

/** Warna kalender acara untuk calendar.css. */
function warna(occurrence: Occurrence): React.CSSProperties {
  return { "--ev": occurrence.color ?? "var(--accent)" } as React.CSSProperties;
}

function jam(occurrence: Occurrence): string {
  if (occurrence.allDay) return "";
  return hhmm(new Date(occurrence.startUtc));
}

/** Jam acara pada satu hari. Bila mulai atau selesainya di hari lain, tanggalnya ikut ditulis. */
function jamHari(o: Occurrence, day: Date): string {
  const sisi = (d: Date, sama: boolean) => (sama ? hhmm(d) : `${d.toLocaleDateString(locale(), { day: "numeric", month: "short" })} ${hhmm(d)}`);
  const mulai = new Date(o.startUtc);
  const selesai = new Date(o.endUtc);
  return `${sisi(mulai, isSameDay(mulai, day))}–${sisi(selesai, isSameDay(new Date(selesai.getTime() - 1), day) || isSameDay(selesai, day))}`;
}

function rentangTeks(occurrence: Occurrence): string {
  const mulai = new Date(occurrence.startUtc);
  const selesai = new Date(occurrence.endUtc);
  const tanggal = mulai.toLocaleDateString(locale(), { weekday: "long", day: "numeric", month: "long", year: "numeric" });
  const akhir = hhmm(selesai);
  // Akhir eksklusif: tengah malam masih milik hari sebelumnya.
  const hariAkhir = new Date(Math.max(mulai.getTime(), selesai.getTime() - 1));
  const sama = isSameDay(mulai, hariAkhir);
  const tanggalAkhir = (occurrence.allDay ? hariAkhir : selesai).toLocaleDateString(locale(), { weekday: "long", day: "numeric", month: "long", year: "numeric" });
  if (occurrence.allDay) return t("{tanggal} · sepanjang hari", { tanggal: sama ? tanggal : `${tanggal} – ${tanggalAkhir}` });
  return sama ? `${tanggal} · ${jam(occurrence)}–${akhir}` : `${tanggal} ${jam(occurrence)} – ${tanggalAkhir} ${akhir}`;
}

function bacaView(): View {
  try {
    const v = localStorage.getItem(VIEW_KEY);
    return v === "week" || v === "day" ? v : "month";
  } catch {
    return "month";
  }
}

/** Pisahkan isian peserta "a@x, b@y" menjadi daftar alamat. */
export function splitAttendees(text: string): string[] {
  return text.split(/[,;\n]/).map((s) => s.trim()).filter(Boolean);
}

/** Menit pengingat dari acara tersimpan. Bisa di luar pilihan form bila dibuat aplikasi lain. */
function alertValue(ev: CalendarEvent | null): string {
  const first = ev?.alerts?.find((a) => !a.absolute);
  if (!first) return "";
  return String(Math.round(-first.offsetSeconds / 60));
}

/** Kapan acara berlangsung, untuk tahu apakah peserta perlu diberi tahu. */
function whenOf(f: Pick<FormState, "allDay" | "startDate" | "startTime" | "endDate" | "endTime" | "timeZone" | "repeat" | "repeatCount">): string {
  const time = f.allDay ? [] : [f.startTime, f.endTime, f.timeZone.trim()];
  return JSON.stringify([f.allDay, f.startDate, f.endDate, ...time, f.repeat, f.repeatCount]);
}

/** Peserta acara lama akan dikirimi perubahan bila disimpan sekarang. */
function tellsPeople(f: FormState): boolean {
  return !!f.original && f.own && f.attendees.trim() !== "" && (whenOf(f) !== f.original.when || f.location !== f.original.location);
}

/** Waktu dinding sebagai angka, tanpa zona supaya tidak terpengaruh DST. NaN bila isian belum utuh. */
const dinding = (date: string, time: string) => Date.parse(`${date}T${time}:00Z`);
const dariDinding = (ms: number) => { const s = new Date(ms).toISOString(); return { date: s.slice(0, 10), time: s.slice(11, 16) }; };
const HARI = 86400000;

/** Awal dipindah: akhir ikut bergeser supaya lama acara tetap. */
function geserMulai(f: FormState, next: { startDate?: string; startTime?: string }): FormState {
  const out = { ...f, ...next };
  const was = f.startWas ?? `${f.startDate}T${f.startTime}`;
  const start = dinding(out.startDate, out.startTime);
  const end = dinding(f.endDate, f.endTime) + start - Date.parse(`${was}:00Z`);
  // Tahun yang sedang diketik bisa di luar jangkauan tanggal biasa.
  if (!Number.isFinite(end) || end < Date.parse("0001-01-01") || end >= Date.parse("+010000-01-01")) return { ...out, startWas: was };
  const to = dariDinding(end);
  return { ...out, endDate: to.date, endTime: to.time, startWas: undefined };
}

/** Semua hari dinyalakan atau dimatikan. Jam tetap diingat supaya bisa kembali. */
function gantiSeharian(f: FormState, allDay: boolean): FormState {
  const start = dinding(f.startDate, f.startTime);
  const end = dinding(f.endDate, f.endTime);
  if (!Number.isFinite(start) || !Number.isFinite(end)) return { ...f, allDay };
  if (allDay) return { ...f, allDay, endDate: f.endTime === "00:00" && end > start ? dariDinding(end - HARI).date : f.endDate };
  if (end > start) return { ...f, allDay };
  const to = dariDinding(start + 3600000);
  return { ...f, allDay, endDate: to.date, endTime: to.time };
}

/** Waktu mulai isian. Detik asli dipertahankan bila mulai tidak diubah. */
function mulaiForm(form: FormState): string {
  const menit = `${form.startDate}T${form.allDay ? "00:00" : form.startTime}`;
  return form.series?.start.slice(0, 16) === menit ? form.series.start : `${menit}:00`;
}

function dariTeksLokal(local: string): Date {
  const d = new Date(local.length === 16 ? `${local}:00` : local);
  return Number.isNaN(d.getTime()) ? new Date() : d;
}

/** Id satu kejadian yang belum dipisah dari serinya (CalDAV): id seri dan jadwal aslinya. */
const partId = (o: Occurrence) => `${o.eventId}#${o.localStart}`;

/** Satu kejadian dalam seri bisa punya isi sendiri. */
function isiKejadian(ev: CalendarEvent, o: Occurrence): string {
  const own = (ev.overrides as Record<string, { description?: unknown }> | null | undefined)?.[o.localStart]?.description;
  return typeof own === "string" ? own : ev.description ?? "";
}

export function Calendar({ backend, readOnly = false, invites = null, request = null, onOpenTask }: { backend: Backend; /** Tidak ada kalender yang boleh ditulis (akun IMAP). */ readOnly?: boolean; /** Lihat `calendarInvites`. */ invites?: boolean | null; request?: CalendarRequest | null; onOpenTask?: (uid: string) => void }) {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [showTasks, setShowTasksState] = useState(bacaTampilTugas);
  function setShowTasks(v: boolean) {
    setShowTasksState(v);
    try { localStorage.setItem(TASKS_KEY, v ? "on" : "off"); } catch { /* penyimpanan tidak tersedia */ }
  }
  const loadTasks = useCallback(() => {
    if (typeof backend.tasks !== "function") return;
    backend.tasks().then(setTasks).catch(() => {});
  }, [backend]);
  const perHariTugas = useMemo(() => (showTasks ? tasksByDay(tasks) : new Map<string, Task[]>()), [tasks, showTasks]);
  function centang(uid: string, done: boolean) {
    setTasks((list) => list.map((x) => (x.uid === uid ? { ...x, status: done ? "done" : "todo" } : x)));
    backend.toggleTask(uid, done).catch((e) => setError(String(e))).finally(loadTasks);
  }
  const chips = (day: Date) => (perHariTugas.get(toDateInput(day)) ?? []).map((x) => (
    <TaskChip key={x.uid} task={x} onToggle={(d) => centang(x.uid, d)} onOpen={() => onOpenTask?.(x.uid)} />
  ));
  const [view, setViewState] = useState<View>(bacaView);
  const [slide, setSlide] = useState<Slide>("");
  // Agenda baru bergerak setelah hari lain dipilih, bukan saat menu dibuka.
  const [hariAwal] = useState(() => toDateInput(new Date()));
  const [hariGanti, setHariGanti] = useState(false);
  const [cursor, setCursor] = useState(() => new Date(new Date().getFullYear(), new Date().getMonth(), 1));
  const [events, setEvents] = useState<Occurrence[]>([]);
  const [calendars, setCalendars] = useState<Kalender[]>([]);
  const [selected, setSelected] = useState<Date>(() => new Date());
  const [detail, setDetail] = useState<Occurrence | null>(null);
  const [detailEvent, setDetailEvent] = useState<CalendarEvent | null>(null);
  const [form, setForm] = useState<FormState | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);
  /** Menunggu kepastian sebelum isian yang sudah diubah dibuang. */
  const [buang, setBuang] = useState(false);
  const isianAwal = useRef("");
  /** Menunggu pilihan: kejadian ini saja, atau seluruh seri. */
  const [choose, setChoose] = useState<"edit" | "delete" | null>(null);
  /** Yang dihapus hanya kejadian yang dibuka. */
  const [only, setOnly] = useState<boolean | null>(null);
  const [addresses, setAddresses] = useState<string[]>([]);
  const fileRef = useRef<HTMLInputElement>(null);
  const handled = useRef<number | null>(null);

  function setView(v: View) {
    if (v !== view) setSlide("fade");
    setViewState(v);
    try { localStorage.setItem(VIEW_KEY, v); } catch { /* penyimpanan tidak tersedia */ }
  }

  const muatan = useRef(0);
  // Rentang yang acaranya sudah datang; sebelum itu agenda belum boleh bilang "tidak ada acara".
  const [dimuat, setDimuat] = useState<string | null>(null);
  const range = useMemo(() => {
    if (view === "week") return weekRangeUtc(selected);
    if (view === "day") return dayRangeUtc(selected);
    return monthRangeUtc(cursor.getFullYear(), cursor.getMonth());
  }, [view, selected, cursor]);

  const load = useCallback(() => {
    // Jawaban rentang lama yang datang terlambat tidak boleh menimpa rentang yang sedang dibuka.
    const seq = ++muatan.current;
    backend.calendarRange(range.from, range.to)
      .then((found) => { if (seq === muatan.current) { setEvents(found); setDimuat(range.from + range.to); } })
      .catch((e) => { if (seq === muatan.current) { setError(String(e)); setDimuat(range.from + range.to); } });
    backend.calendars().then(setCalendars).catch(() => {});
  }, [backend, range.from, range.to]);

  useEffect(() => { load(); }, [load]);
  useEffect(() => { loadTasks(); }, [loadTasks]);
  useEffect(() => backend.subscribe(() => { load(); loadTasks(); }, () => {}), [backend, load, loadTasks]);

  // Saran alamat peserta dari buku alamat (sama seperti saran penerima email).
  useEffect(() => {
    if (!form) return;
    Promise.resolve()
      .then(() => backend.contacts())
      .then((list) => setAddresses(list.flatMap((c) => c.emails.map((e) => e.value))))
      .catch(() => {});
  }, [backend, form !== null]);

  // Isi form saat dibuka, untuk tahu apakah ada yang diubah.
  useEffect(() => { if (form) isianAwal.current = JSON.stringify(form); }, [form !== null]);

  function tutupForm() {
    if (JSON.stringify(form) !== isianAwal.current) { setBuang(true); return; }
    setForm(null);
    setError("");
  }

  // Esc menutup dialog yang terbuka tanpa diteruskan ke penangan global.
  useEffect(() => {
    if (!detail && !form) return;
    const onKey = (e: KeyboardEvent) => {
      // Selama bertanya, Esc milik dialog pertanyaannya.
      if (e.key !== "Escape" || buang) return;
      e.stopPropagation();
      if (form) tutupForm(); else setDetail(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [detail, form, buang]);

  // Rincian lengkap (peserta) untuk dialog detail.
  useEffect(() => {
    setDetailEvent(null);
    if (!detail) return;
    let live = true;
    backend.getEvent(detail.eventId).then((ev) => { if (live) setDetailEvent(ev); }).catch(() => {});
    return () => { live = false; };
  }, [backend, detail]);

  const grid = useMemo(() => monthGrid(cursor.getFullYear(), cursor.getMonth()), [cursor]);
  const today = new Date();

  const perHari = useMemo(() => {
    const map = new Map<string, Occurrence[]>();
    for (const occurrence of events) {
      for (const key of daysOf(occurrence.startUtc, occurrence.endUtc, range)) {
        const list = map.get(key) ?? [];
        list.push(occurrence);
        map.set(key, list);
      }
    }
    return map;
  }, [events, range]);

  const hariKey = toDateInput(selected);
  const hariIni = perHari.get(hariKey) ?? [];
  // Acara setelah hari terpilih, dari rentang yang sudah dimuat.
  const berikutnya = events.filter((o) => toDateInput(new Date(o.startUtc)) > hariKey).sort((a, b) => a.startUtc.localeCompare(b.startUtc)).slice(0, 5);
  useEffect(() => { if (hariKey !== hariAwal) setHariGanti(true); }, [hariKey, hariAwal]);

  function pilihTanggal(d: Date) {
    setSelected(d);
    setCursor(new Date(d.getFullYear(), d.getMonth(), 1));
  }

  function keHariIni() {
    const n = new Date();
    // Bergerak hanya bila periodenya memang berganti.
    const asal = view === "month" ? cursor : days[0];
    const tujuan = view === "month" ? new Date(n.getFullYear(), n.getMonth(), 1) : view === "week" ? weekDays(n)[0] : new Date(n.getFullYear(), n.getMonth(), n.getDate());
    if (!isSameDay(asal, tujuan)) setSlide(tujuan > asal ? "next" : "prev");
    pilihTanggal(n);
  }

  function geser(langkah: number) {
    setSlide(langkah > 0 ? "next" : "prev");
    if (view === "month") {
      // Hari yang dipilih ikut pindah, supaya agenda di kanan selalu dari bulan yang sedang dimuat.
      const akhir = new Date(cursor.getFullYear(), cursor.getMonth() + langkah + 1, 0).getDate();
      pilihTanggal(new Date(cursor.getFullYear(), cursor.getMonth() + langkah, Math.min(selected.getDate(), akhir)));
      return;
    }
    const hari = view === "week" ? 7 : 1;
    pilihTanggal(new Date(selected.getFullYear(), selected.getMonth(), selected.getDate() + langkah * hari));
  }

  // Impor .ics belum tersedia untuk Exchange.
  const bisaImpor = !readOnly && !backend.server?.startsWith("ews:");
  const unit = view === "month" ? t("Bulan") : view === "week" ? t("Minggu") : t("Hari");
  const days = view === "week" ? weekDays(selected) : [new Date(selected.getFullYear(), selected.getMonth(), selected.getDate())];
  const judul = view === "month" ? formatMonthTitle(cursor)
    : view === "day" ? selected.toLocaleDateString(locale(), { weekday: "long", day: "numeric", month: "long", year: "numeric" })
    : `${days[0].getDate()} – ${days[6].toLocaleDateString(locale(), { day: "numeric", month: "long", year: "numeric" })}`;

  function formBaru(mulai?: Date): FormState {
    const tulis = calendars.find((c) => c.canWrite) ?? calendars[0];
    const awal = mulai ?? new Date(selected.getFullYear(), selected.getMonth(), selected.getDate(), 9, 0);
    const selesai = new Date(awal.getTime() + 60 * 60 * 1000);
    return {
      id: null,
      title: "",
      allDay: false,
      startDate: toDateInput(awal),
      startTime: toTimeInput(awal),
      endDate: toDateInput(selesai),
      endTime: toTimeInput(selesai),
      location: "",
      description: "",
      repeat: "none",
      repeatCount: "",
      calendarId: tulis?.id ?? "",
      timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? "UTC",
      attendees: "",
      canEditAttendees: true,
      alert: "",
      series: null,
      seriesPart: false,
      wholeSeries: false,
      own: true,
      original: null,
    };
  }

  // Permintaan dari email (Lihat di kalender, Buat acara dari email). Tiap permintaan diproses sekali.
  useEffect(() => {
    if (!request || handled.current === request.seq) return;
    handled.current = request.seq;
    if (request.date) {
      pilihTanggal(dariTeksLokal(request.date));
      if (view === "month") setView("day");
    }
    if (request.draft && !readOnly) {
      const now = new Date();
      const jamBerikut = new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours() + 1, 0);
      setForm({ ...formBaru(jamBerikut), title: request.draft.title, description: request.draft.description.slice(0, 2000) });
      setError("");
    }
    // formBaru memakai data terbaru saat permintaan datang; cukup bergantung pada permintaannya.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [request]);

  async function ubah(occurrence: Occurrence, one = false, whole = false) {
    // Tanpa rincian, form akan kosong dan menimpa pengulangan, peserta, dan deskripsi.
    // Satu kejadian bisa punya judul, jam, atau tempat sendiri, jadi rinciannya dibaca terpisah.
    let ev = one ? null : detailEvent;
    if (!ev) {
      setBusy(true);
      setError("");
      try {
        ev = await backend.getEvent(one ? partId(occurrence) : occurrence.eventId);
      } catch (e) {
        setError(String(e));
        return;
      } finally {
        setBusy(false);
      }
    }
    if (one) formUbah({ ...occurrence, eventId: partId(occurrence) }, ev);
    else formUbah(occurrence, ev, whole);
  }

  function formUbah(occurrence: Occurrence, ev: CalendarEvent, whole = false) {
    // Form mengubah seluruh seri, jadi pakai awal seri (waktu di zona acara), bukan kejadian yang diklik.
    const start = ev.start || occurrence.localStart;
    const lama = new Date(occurrence.endUtc).getTime() - new Date(occurrence.startUtc).getTime();
    const end = addDuration(start, ev.duration ?? "") ?? addDuration(start, minutesToDuration(lama / 60000)) ?? start;
    const series = seriesOf(ev, start);
    const timeZone = ev.timeZone ?? Intl.DateTimeFormat().resolvedOptions().timeZone ?? "UTC";
    const people = (ev.participants ?? []).filter((p) => p.role !== "owner");
    // Exchange: peserta yang belum dimuat tidak boleh diubah, supaya yang ada tidak tertimpa.
    const own = ev.attendeesLoaded !== false && (!ev.organizerEmail || ev.organizerEmail.toLowerCase() === backend.account.toLowerCase());
    const allDay = ev.allDay ?? occurrence.allDay;
    const when = {
      allDay,
      startDate: start.slice(0, 10),
      startTime: start.slice(11, 16),
      endDate: allDay && end > start && end.slice(11, 16) === "00:00" ? dariDinding(Date.parse(`${end}Z`) - HARI).date : end.slice(0, 10),
      endTime: end.slice(11, 16),
      timeZone,
      repeat: repeatChoice(series),
      repeatCount: repeatCountText(series),
    };
    setForm({
      ...when,
      id: occurrence.eventId,
      // Kejadian yang diklik bisa punya judul sendiri; form mengubah serinya.
      title: ev.title ?? occurrence.title,
      location: ev.location ?? "",
      description: ev.description ?? "",
      calendarId: occurrence.calendarId,
      attendees: people.map((p) => p.email).join(", "),
      own,
      // JMAP: daftar peserta milik serinya, jadi tidak diubah per kejadian.
      canEditAttendees: own && !whole && !(invites == null && occurrence.eventId.includes("#")),
      alert: alertValue(ev),
      series,
      seriesPart: ev.seriesPart ?? false,
      wholeSeries: whole,
      original: { title: ev.title ?? occurrence.title, description: ev.description ?? "", location: ev.location ?? "", timeZone, floatingDay: allDay && !ev.timeZone, calendarId: occurrence.calendarId, loaded: ev.descriptionLoaded ?? null, alert: alertValue(ev), attendees: own ? people.map((p) => ({ email: p.email, optional: p.role === "optional" })) : null, attendeesMissing: ev.attendeesLoaded === false, when: whenOf(when) },
    });
    setDetail(null);
    setError("");
  }

  async function simpan() {
    if (!form) return;
    // Selisih waktu dinding: dihitung tanpa zona supaya durasi tidak berubah karena DST komputer.
    const mulai = dinding(form.startDate, form.allDay ? "00:00" : form.startTime);
    const selesai = form.allDay ? dinding(form.endDate, "00:00") + HARI : dinding(form.endDate, form.endTime);
    if (!Number.isFinite(mulai) || !Number.isFinite(selesai)) {
      setError(t("Tanggal atau waktu tidak valid"));
      return;
    }
    if (selesai <= mulai) {
      setError(t("Waktu selesai harus setelah waktu mulai."));
      return;
    }
    if (dateMoveBlocked(form.series, form.repeat, mulaiForm(form))) {
      setError(t("Tanggal seri ini tidak bisa dipindah karena aturannya dibuat aplikasi lain. Pilih pengulangan lain, atau ubah tanggalnya di aplikasi itu."));
      return;
    }
    const input: EventInput = {
      id: form.id,
      calendarId: form.calendarId,
      title: form.title,
      description: form.description,
      location: form.location,
      start: mulaiForm(form),
      timeZone: form.timeZone.trim() ? form.timeZone.trim() : null,
      duration: minutesToDuration((selesai - mulai) / 60000),
      allDay: form.allDay,
      // Exchange hanya menulis deskripsi dan zona yang benar-benar diubah.
      ...(form.original && {
        descriptionChanged: form.description !== form.original.description,
        locationChanged: form.location !== form.original.location,
        ...(form.wholeSeries && { wholeSeries: true }),
        titleChanged: form.title.trim() !== form.original.title.trim(),
        calendarChanged: form.calendarId !== form.original.calendarId,
        timeChanged: whenOf(form) !== form.original.when,
        descriptionLoaded: form.original.loaded === true,
        // Acara seharian tanpa zona yang diberi jam butuh zona.
        timeZoneChanged: form.timeZone.trim() !== form.original.timeZone || (form.original.floatingDay && !form.allDay),
        alertChanged: form.alert !== form.original.alert,
        ...(form.original.attendees && { attendeesBefore: form.original.attendees }),
      }),
      ...repeatInput(form.series, { repeat: form.repeat, repeatCount: form.repeatCount, start: mulaiForm(form) }),
      attendees: form.canEditAttendees ? splitAttendees(form.attendees) : [],
      // Nilai di luar pilihan hanya mungkin bila tidak diubah, jadi tidak perlu dikirim.
      alertMinutes: ALERT_OPTIONS.some((o) => o.value !== "" && o.value === form.alert) ? Number(form.alert) : null,
    };
    setBusy(true);
    setError("");
    try {
      await backend.saveEvent(input);
      setForm(null);
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function hapus(occurrence: Occurrence, notify: boolean) {
    setBusy(true);
    setError("");
    try {
      // Tanpa pilihan yang jelas, jangan pernah menghapus seluruh seri.
      if (tukar) await backend.deleteEvent(occurrence.eventId, notify, only === false);
      else await backend.deleteEvent(only ? partId(occurrence) : occurrence.eventId, notify);
      setDetail(null);
      setConfirm(false);
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function impor(file: File) {
    setNotice("");
    setError("");
    if (file.size > 2 * 1024 * 1024) {
      setError(t("Berkas paling besar 2 MB"));
      return;
    }
    setBusy(true);
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      let bin = "";
      for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
      const n = await backend.importIcs(btoa(bin));
      setNotice(t("{n} acara diimpor.", { n }));
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
      if (fileRef.current) fileRef.current.value = "";
    }
  }

  function bukaDetail(o: Occurrence) {
    setDetail(o);
    setConfirm(false);
    setChoose(null);
    setOnly(null);
    setError("");
  }

  const peserta = (detailEvent?.participants ?? []).filter((p) => p.email);
  // Menghapus rapat buatan sendiri membatalkannya untuk peserta. Rapat yang sudah lewat tidak perlu dibatalkan.
  const batal = !!detail && invites !== false && peserta.some((p) => p.role !== "owner")
    && (detailEvent?.organizerEmail ?? "").toLowerCase() === backend.account.toLowerCase()
    && (detail.recurring || new Date(detail.endUtc).getTime() > Date.now());

  // Kalender orang lain yang dibagikan bisa hanya untuk dibaca.
  const tetap = readOnly || calendars.find((c) => c.id === detail?.calendarId)?.canWrite === false;
  // Exchange memecah seri per kejadian; seluruh serinya ditunjuk lewat kejadian yang dibuka.
  const tukar = invites == null && !!detail && !!detailEvent?.seriesPart;
  // Serinya harus sudah ada di server sebelum satu kejadiannya bisa dipisah.
  const satuan = tukar || (!!detail?.recurring && !detail.eventId.startsWith("local-"));
  const undang = !!form && form.canEditAttendees && invites !== false;

  return (
    <section className="calendar" aria-label={t("Kalender")}>
      <div className="cal-main">
        <div className="bar">
          <button className="btn-line" onClick={keHariIni}>{t("Hari ini")}</button>
          <button className="icon-btn" aria-label={t("{unit} sebelumnya", { unit })} onClick={() => geser(-1)}><IconChevronLeft size={17} /></button>
          <button className="icon-btn" aria-label={t("{unit} berikutnya", { unit })} onClick={() => geser(1)}><IconChevronRight size={17} /></button>
          <h2 key={judul} className={`cal-title ${slide && "cal-slide fade"}`} title={judul}>{judul}</h2>
          <span className="grow" />
          <div className="cal-views cal-seg" role="group" aria-label={t("Tampilan")} style={{ "--seg": VIEWS.findIndex((v) => v.value === view) } as React.CSSProperties}>
            {VIEWS.map((v) => (
              <button key={v.value} className={view === v.value ? "on" : ""} aria-pressed={view === v.value} onClick={() => setView(v.value)}>{t(v.text)}</button>
            ))}
          </div>
          <button className={`btn-line cal-task-filter ${showTasks ? "on" : ""}`} aria-pressed={showTasks} title={t("Tampilkan tugas")} onClick={() => setShowTasks(!showTasks)}>{t("Tugas")}</button>
          {bisaImpor && <><button className="icon-btn" aria-label={t("Impor .ics")} title={t("Impor .ics")} disabled={busy} onClick={() => fileRef.current?.click()}><IconFileImport size={17} /></button>
          <input ref={fileRef} type="file" accept=".ics,text/calendar" hidden data-testid="ics-input"
            onChange={(e) => { const f = e.target.files?.[0]; if (f) void impor(f); }} /></>}
          {!readOnly && <button className="btn-dark" onClick={() => { setForm(formBaru()); setError(""); }}><IconPlus size={15} /> {" "}{t("Acara baru")}</button>}
        </div>
        {error && !form && !detail && <p className="error" role="alert">{error}</p>}
        {notice && <p className="note" role="status">{notice}</p>}
        {view === "month" ? (
          <>
            <div className="cal-weekdays">{WEEKDAYS.map((d) => <span key={d}>{t(d)}</span>)}</div>
            <div className="cal-frame">
            <div key={toDateInput(cursor)} className={`cal-grid cal-slide ${slide}`}>
              {grid.map((day) => {
                const list = perHari.get(toDateInput(day)) ?? [];
                const longgar = list.length + (perHariTugas.get(toDateInput(day))?.length ?? 0) <= 2;
                const luar = day.getMonth() !== cursor.getMonth();
                return (
                  <div
                    key={toDateInput(day)}
                    role="button"
                    tabIndex={0}
                    className={`cal-cell ${longgar ? "longgar" : ""} ${luar ? "luar" : ""} ${isSameDay(day, today) ? "hari-ini" : ""} ${isSameDay(day, selected) ? "dipilih" : ""}`}
                    onClick={() => setSelected(day)}
                    onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setSelected(day); } }}
                    aria-label={day.toLocaleDateString(locale(), { day: "numeric", month: "long", year: "numeric" })}
                  >
                    <span className="cal-date">{day.getDate()}</span>
                    {chips(day).slice(0, 3)}
                    {chips(day).length > 3 && <span className="cal-more">+{chips(day).length - 3} {" "}{t("tugas")}</span>}
                    {list.slice(0, 3).map((occurrence) => (
                      <span key={`${occurrence.eventId}-${occurrence.localStart}`} className="cal-chip" title={occurrence.title} style={warna(occurrence)}
                        role="button" tabIndex={0}
                        onClick={(e) => { e.stopPropagation(); bukaDetail(occurrence); }}
                        onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); e.stopPropagation(); bukaDetail(occurrence); } }}>
                        <span className="cal-dot" style={{ background: occurrence.color ?? "var(--accent)" }} />
                        {!occurrence.allDay && isSameDay(new Date(occurrence.startUtc), day) && <span className="cal-chip-time">{jam(occurrence)}</span>}
                        <span className="cal-chip-title">{occurrence.title}</span>
                      </span>
                    ))}
                    {list.length > 3 && <span className="cal-more">+{list.length - 3} {" "}{t("lagi")}</span>}
                  </div>
                );
              })}
            </div>
            </div>
          </>
        ) : (
          <WeekView slide={slide} days={days} events={events} onOpen={bukaDetail} taskCells={days.map((d) => { const c = chips(d); return c.length ? c : null; })}
            onSlot={(start) => { if (readOnly) return; setForm(formBaru(start)); setError(""); }} />
        )}
      </div>

      <aside className="cal-agenda" aria-label={t("Agenda hari terpilih")}>
        <h3>{selected.toLocaleDateString(locale(), { weekday: "long", day: "numeric", month: "long", year: "numeric" })}</h3>
        <div key={hariKey} className={`cal-agenda-day ${hariGanti || hariAwal !== hariKey ? "ganti" : ""}`}>
        {chips(selected).length > 0 && <div className="cal-agenda-tasks" aria-label={t("Tugas")}>{chips(selected)}</div>}
        {hariIni.length === 0 && dimuat === range.from + range.to && (chips(selected).length > 0
          ? <p className="note">{t("Tidak ada acara.")}</p>
          : <div className="cal-empty"><IconCalendar size={30} stroke={1.4} aria-hidden="true" /><p className="note">{t("Tidak ada acara.")}</p></div>)}
        {hariIni.map((occurrence) => (
          <button key={`${occurrence.eventId}-${occurrence.localStart}`} className="cal-agenda-item" style={warna(occurrence)} onClick={() => bukaDetail(occurrence)}>
            <span className="cal-dot" style={{ background: occurrence.color ?? "var(--accent)" }} />
            <span>
              <b>{occurrence.title}</b>
              <small>{occurrence.allDay ? t("Sepanjang hari") : jamHari(occurrence, selected)}</small>
            </span>
          </button>
        ))}
        {berikutnya.length > 0 && (
          <section className="cal-next" aria-label={t("Berikutnya")}>
            <h4>{t("Berikutnya")}</h4>
            {berikutnya.map((o) => (
              <button key={`${o.eventId}-${o.startUtc}`} style={warna(o)} onClick={() => bukaDetail(o)}>
                <span className="cal-dot" style={{ background: o.color ?? "var(--accent)" }} />
                <span><b>{o.title}</b><small>{new Date(o.startUtc).toLocaleDateString(locale(), { weekday: "short", day: "numeric", month: "short" })}{!o.allDay && `, ${jam(o)}`}</small></span>
              </button>
            ))}
          </section>
        )}
        </div>
      </aside>

      {detail && (
        <div className="overlay" onClick={() => setDetail(null)}>
          <div className="cal-dialog" role="dialog" aria-modal="true" aria-label={t("Rincian acara")} onClick={(e) => e.stopPropagation()}>
            <h3><span className="cal-dot" style={{ background: detail.color ?? "var(--accent)" }} />{detail.title}</h3>
            <p className="cal-line"><IconClock size={14} /> {rentangTeks(detail)}</p>
            {(detail.location ?? detailEvent?.location) && <p className="cal-line"><IconMapPin size={14} /> {detail.location ?? detailEvent?.location}</p>}
            {peserta.length > 0 && (
              <div className="cal-people" aria-label={t("Peserta")}>
                <p className="cal-line"><IconUsers size={14} /> {" "}{t("Peserta")}</p>
                <ul>
                  {peserta.map((p) => (
                    <li key={p.id}>
                      <span className="cal-person">{p.name || p.email}{p.role === "owner" && <small> {" "}{t("· penyelenggara")}</small>}</span>
                      <span className={`cal-status s-${p.status}`}>{STATUS_TEXT[p.status] ? t(STATUS_TEXT[p.status]) : p.status}</span>
                    </li>
                  ))}
                </ul>
              </div>
            )}
            {detailEvent && <EventNotes key={detail.eventId + detail.localStart} backend={backend} description={isiKejadian(detailEvent, detail)} />}
            {detailEvent?.descriptionLoaded === false && <p className="note">{t("Isi acara belum termuat dari server. Coba sinkronkan lagi.")}</p>}
            {tetap && detailEvent?.rulesPartial && <p className="note">{t("Pengulangan acara ini belum sepenuhnya didukung, jadi sebagian jadwalnya mungkin tidak tampil.")}</p>}
            {!tetap && detail.recurring && !satuan && <p className="note">{t("Perubahan berlaku untuk seluruh seri.")}</p>}
            {error && <p className="error" role="alert">{error}</p>}
            <div className="cal-dialog-foot">
              {!tetap && !confirm && !choose && <button className="btn-line" disabled={busy} onClick={() => (satuan ? setChoose("edit") : void ubah(detail))}>{t("Ubah")}</button>}
              {tetap ? <span className="note">{t("Hanya bisa dibaca")}</span> : choose ? (
                <>
                  <span className="note">{choose === "edit" ? t("Ubah yang mana?") : t("Hapus yang mana?")}</span>
                  {[true, false].map((one) => (
                    <button key={String(one)} className="btn-line" disabled={busy} onClick={() => {
                      setChoose(null);
                      if (choose === "edit") void ubah(detail, one && !tukar, !one && tukar);
                      else { setOnly(one); setConfirm(true); }
                    }}>{one ? t("Kejadian ini saja") : t("Seluruh seri")}</button>
                  ))}
                  <button className="btn-line" onClick={() => setChoose(null)}>{t("Batal")}</button>
                </>
              ) : confirm ? (
                <>
                  <span className="note">{batal ? t("Kabari peserta bahwa rapat ini batal?") : only ? t("Hapus kejadian ini saja?") : only === false ? t("Hapus seluruh seri?") : t("Yakin hapus?")}</span>
                  <button className="btn-line danger" disabled={busy} onClick={() => void hapus(detail, batal)}>{batal ? t("Hapus dan kabari") : t("Ya, hapus")}</button>
                  {/* Server CalDAV selalu mengabari bila satu kejadian dari seri dihapus. */}
                  {batal && !(invites && (only || detailEvent?.seriesPart)) && <button className="btn-line" disabled={busy} onClick={() => void hapus(detail, false)}>{t("Hapus tanpa mengabari")}</button>}
                  <button className="btn-line" onClick={() => setConfirm(false)}>{t("Batal")}</button>
                </>
              ) : (
                <button className="btn-line" onClick={() => (satuan ? setChoose("delete") : setConfirm(true))}><IconTrash size={14} /> {" "}{t("Hapus")}</button>
              )}
              <span className="grow" />
              <button className="btn-dark" onClick={() => setDetail(null)}>{t("Tutup")}</button>
            </div>
          </div>
        </div>
      )}

      {form && (
        <div className="overlay" onClick={tutupForm}>
          <div className="cal-dialog" role="dialog" aria-modal="true" aria-label={form.id ? t("Ubah acara") : t("Acara baru")} onClick={(e) => e.stopPropagation()}>
            <h3>{form.id ? t("Ubah acara") : t("Acara baru")}</h3>
            <div className="field">
              <label htmlFor="ev-title">{t("Judul")}</label>
              <input id="ev-title" value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} />
            </div>
            {!form.wholeSeries && <label className="cal-check">
              <input type="checkbox" checked={form.allDay}
                onChange={(e) => setForm(gantiSeharian(form, e.target.checked))} />
              
              {t("Semua hari")}
            </label>}
            {form.series && form.series.rules.length > 0 && (
              <p className="note cal-hint">{t("Perubahan berlaku untuk seluruh seri.")} {t("Mulai dan selesai adalah kejadian pertama seri ini.")}</p>
            )}
            {form.wholeSeries ? <p className="note cal-hint">{t("Perubahan berlaku untuk seluruh seri.")} {t("Jam dan tanggal diubah per kejadian.")} {tellsPeople(form) && t("Semua peserta akan dikirimi perubahan jam atau tempat ini.")}</p>
              : form.seriesPart && <p className="note cal-hint">{t("Acara ini bagian dari seri. Hanya kejadian ini yang diubah.")}</p>}
            {!form.wholeSeries && <><div className="cal-row">
              <div className="field">
                <label htmlFor="ev-start">{t("Mulai")}</label>
                <input id="ev-start" type="date" required value={form.startDate} onChange={(e) => setForm(geserMulai(form, { startDate: e.target.value }))} />
              </div>
              {!form.allDay && (
                <div className="field">
                  <label htmlFor="ev-start-time">{t("Jam mulai")}</label>
                  <input id="ev-start-time" type="time" value={form.startTime} onChange={(e) => setForm(geserMulai(form, { startTime: e.target.value }))} />
                </div>
              )}
            </div>
            <div className="cal-row">
              <div className="field">
                <label htmlFor="ev-end">{t("Selesai")}</label>
                <input id="ev-end" type="date" required value={form.endDate} onChange={(e) => setForm({ ...form, endDate: e.target.value })} />
              </div>
              {!form.allDay && (
                <div className="field">
                  <label htmlFor="ev-end-time">{t("Jam selesai")}</label>
                  <input id="ev-end-time" type="time" value={form.endTime} onChange={(e) => setForm({ ...form, endTime: e.target.value })} />
                </div>
              )}
            </div>
            </>}
            <div className="field">
              <label htmlFor="ev-loc">{t("Lokasi")}</label>
              <input id="ev-loc" value={form.location} onChange={(e) => setForm({ ...form, location: e.target.value })} />
            </div>
            {!form.wholeSeries && <><div className="field">
              <label htmlFor="ev-people">{t("Peserta")}</label>
              <input id="ev-people" list="ev-people-list" value={form.attendees} disabled={!undang}
                placeholder={t("alamat@contoh.co.id, dipisah koma")}
                onChange={(e) => setForm({ ...form, attendees: e.target.value })} />
              <datalist id="ev-people-list">
                {addresses.map((a) => {
                  const sebelum = form.attendees.includes(",") ? form.attendees.slice(0, form.attendees.lastIndexOf(",") + 1) + " " : "";
                  return <option key={a} value={`${sebelum}${a}`} />;
                })}
              </datalist>
            </div>
            <p className="note cal-hint">{invites === false ? t("Server ini tidak mengirim undangan, jadi peserta tidak bisa diatur dari sini.") : invites && form.original && form.canEditAttendees && form.attendees.trim() ? t("Server mengabari semua peserta setiap kali acara ini diubah, termasuk judulnya.") : tellsPeople(form) ? t("Semua peserta akan dikirimi perubahan jam atau tempat ini.") : form.canEditAttendees ? t("Server yang akan mengirim undangan.") : form.own && form.seriesPart ? t("Peserta diubah lewat seluruh seri.") : form.original?.attendeesMissing ? t("Peserta belum berhasil dimuat, jadi belum bisa diubah.") : t("Peserta diatur oleh penyelenggara.")}</p>
            </>}
            <div className="field">
              <label htmlFor="ev-desc">{t("Deskripsi")}</label>
              <textarea id="ev-desc" rows={3} value={form.description} disabled={form.original?.loaded === false}
                onChange={(e) => setForm({ ...form, description: e.target.value })} />
              {form.original?.loaded === false && <p className="note cal-hint">{t("Deskripsi belum berhasil dimuat, jadi belum bisa diubah.")}</p>}
            </div>
            {!form.seriesPart && (
              <div className="cal-row">
                <div className="field">
                  <label htmlFor="ev-repeat">{t("Ulangi")}</label>
                  <select id="ev-repeat" value={form.repeat}
                    onChange={(e) => {
                      const repeat = e.target.value;
                      // Kembali ke aturan khusus berarti kembali ke jumlah aslinya.
                      const repeatCount = repeat === CUSTOM && form.series ? repeatCountText(form.series) : form.repeatCount;
                      setForm({ ...form, repeat, repeatCount });
                    }}>
                    {form.series && repeatChoice(form.series) === CUSTOM && (
                      <option value={CUSTOM}>{customText(form.series, mulaiForm(form))}</option>
                    )}
                    {REPEAT_OPTIONS.map((o) => <option key={o.value} value={o.value}>{t(o.text)}</option>)}
                  </select>
                </div>
                {countEditable(form.series, form.repeat) && (
                  <div className="field">
                    <label htmlFor="ev-count">{t("Berapa kali")}</label>
                    <input id="ev-count" type="number" min={1} max={500} value={form.repeatCount}
                      onChange={(e) => setForm({ ...form, repeatCount: e.target.value })} />
                  </div>
                )}
              </div>
            )}
            <div className="field">
              <label htmlFor="ev-alert">{t("Pengingat")}</label>
              <select id="ev-alert" value={form.alert} onChange={(e) => setForm({ ...form, alert: e.target.value })}>
                {form.original && !ALERT_OPTIONS.some((o) => o.value === form.original?.alert) && (
                  <option value={form.original.alert}>{t("{n} menit sebelumnya", { n: form.original.alert })}</option>
                )}
                {ALERT_OPTIONS.map((o) => <option key={o.value} value={o.value}>{t(o.text)}</option>)}
              </select>
            </div>
            {!form.wholeSeries && <div className="cal-row">
              <div className="field">
                <label htmlFor="ev-cal">{t("Kalender")}</label>
                <select id="ev-cal" disabled={form.seriesPart} value={form.calendarId} onChange={(e) => setForm({ ...form, calendarId: e.target.value })}>
                  {calendars.filter((c) => c.canWrite).map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
                </select>
              </div>
              <div className="field">
                <label htmlFor="ev-zone">{t("Zona waktu")}</label>
                <input id="ev-zone" value={form.timeZone} onChange={(e) => setForm({ ...form, timeZone: e.target.value })} />
              </div>
            </div>}
            {error && <p className="error" role="alert">{error}</p>}
            <div className="cal-dialog-foot">
              <button className="btn-dark" disabled={busy} onClick={() => void simpan()}>{t("Simpan")}</button>
              <button className="btn-line" disabled={busy} onClick={() => { setForm(null); setError(""); }}>{t("Batal")}</button>
            </div>
          </div>
        </div>
      )}
      {buang && <ConfirmDialog title={t("Buang perubahan acara ini?")} text={t("Isian yang belum disimpan akan hilang.")} action={t("Buang")}
        run={() => { setForm(null); setError(""); }} onClose={() => setBuang(false)} />}
    </section>
  );
}
