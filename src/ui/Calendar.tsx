import { useCallback, useEffect, useMemo, useState } from "react";
import { IconChevronLeft, IconChevronRight, IconClock, IconPlus, IconTrash } from "@tabler/icons-react";
import type { Backend, Calendar as Kalender, EventInput, Occurrence } from "../data/backend";
import {
  formatMonthTitle, isSameDay, minutesToDuration, monthGrid, monthRangeUtc, toDateInput, toTimeInput, WEEKDAYS,
} from "./calendarGrid";

type FormState = {
  id: string | null;
  title: string;
  allDay: boolean;
  startDate: string;
  startTime: string;
  endDate: string;
  endTime: string;
  location: string;
  description: string;
  repeat: string;
  repeatCount: string;
  calendarId: string;
  timeZone: string;
};

const REPEAT_OPTIONS: { value: string; text: string }[] = [
  { value: "none", text: "Tidak berulang" },
  { value: "daily", text: "Setiap hari" },
  { value: "weekly", text: "Setiap minggu" },
  { value: "monthly", text: "Setiap bulan" },
  { value: "yearly", text: "Setiap tahun" },
];

function jam(occurrence: Occurrence): string {
  if (occurrence.all_day) return "";
  const d = new Date(occurrence.startUtc);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

function rentangTeks(occurrence: Occurrence): string {
  const mulai = new Date(occurrence.startUtc);
  const selesai = new Date(occurrence.endUtc);
  const tanggal = mulai.toLocaleDateString("id-ID", { weekday: "long", day: "numeric", month: "long", year: "numeric" });
  if (occurrence.all_day) return `${tanggal} · sepanjang hari`;
  const akhir = selesai.toLocaleTimeString("id-ID", { hour: "2-digit", minute: "2-digit" });
  return `${tanggal} · ${jam(occurrence)}–${akhir}`;
}

export function Calendar({ backend }: { backend: Backend }) {
  const [cursor, setCursor] = useState(() => new Date(new Date().getFullYear(), new Date().getMonth(), 1));
  const [events, setEvents] = useState<Occurrence[]>([]);
  const [calendars, setCalendars] = useState<Kalender[]>([]);
  const [selected, setSelected] = useState<Date>(() => new Date());
  const [detail, setDetail] = useState<Occurrence | null>(null);
  const [form, setForm] = useState<FormState | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);

  const load = useCallback(() => {
    const { from, to } = monthRangeUtc(cursor.getFullYear(), cursor.getMonth());
    backend.calendarRange(from, to).then(setEvents).catch((e) => setError(String(e)));
    backend.calendars().then(setCalendars).catch(() => {});
  }, [backend, cursor]);

  useEffect(() => { load(); }, [load]);
  useEffect(() => backend.subscribe(load, () => {}), [backend, load]);

  const grid = useMemo(() => monthGrid(cursor.getFullYear(), cursor.getMonth()), [cursor]);
  const today = new Date();

  const perHari = useMemo(() => {
    const map = new Map<string, Occurrence[]>();
    for (const occurrence of events) {
      const key = toDateInput(new Date(occurrence.startUtc));
      const list = map.get(key) ?? [];
      list.push(occurrence);
      map.set(key, list);
    }
    return map;
  }, [events]);

  const hariIni = perHari.get(toDateInput(selected)) ?? [];

  function geser(bulan: number) {
    setCursor(new Date(cursor.getFullYear(), cursor.getMonth() + bulan, 1));
  }

  function formBaru(): FormState {
    const tulis = calendars.find((c) => c.can_write) ?? calendars[0];
    const mulai = new Date(selected.getFullYear(), selected.getMonth(), selected.getDate(), 9, 0);
    const selesai = new Date(mulai.getTime() + 60 * 60 * 1000);
    return {
      id: null,
      title: "",
      allDay: false,
      startDate: toDateInput(mulai),
      startTime: toTimeInput(mulai),
      endDate: toDateInput(selesai),
      endTime: toTimeInput(selesai),
      location: "",
      description: "",
      repeat: "none",
      repeatCount: "",
      calendarId: tulis?.id ?? "",
      timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? "UTC",
    };
  }

  function formUbah(occurrence: Occurrence) {
    const mulai = new Date(occurrence.startUtc);
    const selesai = new Date(occurrence.endUtc);
    setForm({
      id: occurrence.eventId,
      title: occurrence.title,
      allDay: occurrence.all_day,
      startDate: toDateInput(mulai),
      startTime: toTimeInput(mulai),
      endDate: toDateInput(selesai),
      endTime: toTimeInput(selesai),
      location: "",
      description: "",
      repeat: occurrence.recurring ? "weekly" : "none",
      repeatCount: "",
      calendarId: occurrence.calendarId,
      timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? "UTC",
    });
    setDetail(null);
    setError("");
  }

  async function simpan() {
    if (!form) return;
    const jamMulai = form.allDay ? "00:00" : form.startTime;
    const jamSelesai = form.allDay ? "00:00" : form.endTime;
    const mulai = new Date(`${form.startDate}T${jamMulai}:00`).getTime();
    const selesai = new Date(`${form.endDate}T${jamSelesai}:00`).getTime();
    if (!Number.isFinite(mulai) || !Number.isFinite(selesai)) {
      setError("Tanggal atau waktu tidak valid");
      return;
    }
    if (selesai <= mulai) {
      setError("Waktu selesai harus setelah waktu mulai.");
      return;
    }
    const input: EventInput = {
      id: form.id,
      calendarId: form.calendarId,
      title: form.title,
      description: form.description,
      location: form.location,
      start: `${form.startDate}T${jamMulai}:00`,
      timeZone: form.timeZone.trim() ? form.timeZone.trim() : null,
      duration: minutesToDuration((selesai - mulai) / 60000),
      allDay: form.allDay,
      repeat: form.repeat,
      repeatCount: form.repeatCount.trim() ? Number(form.repeatCount) : null,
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

  async function hapus(occurrence: Occurrence) {
    setBusy(true);
    setError("");
    try {
      await backend.deleteEvent(occurrence.eventId);
      setDetail(null);
      setConfirm(false);
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="calendar" aria-label="Kalender">
      <div className="cal-main">
        <div className="bar">
          <button className="btn-line" onClick={() => { setCursor(new Date(today.getFullYear(), today.getMonth(), 1)); setSelected(new Date()); }}>Hari ini</button>
          <button className="icon-btn" aria-label="Bulan sebelumnya" onClick={() => geser(-1)}><IconChevronLeft size={17} /></button>
          <button className="icon-btn" aria-label="Bulan berikutnya" onClick={() => geser(1)}><IconChevronRight size={17} /></button>
          <h2 className="cal-title">{formatMonthTitle(cursor)}</h2>
          <span className="grow" />
          <button className="btn-dark" onClick={() => { setForm(formBaru()); setError(""); }}><IconPlus size={15} /> Acara baru</button>
        </div>
        {error && !form && !detail && <p className="error" role="alert">{error}</p>}
        <div className="cal-weekdays">{WEEKDAYS.map((d) => <span key={d}>{d}</span>)}</div>
        <div className="cal-grid">
          {grid.map((day) => {
            const list = perHari.get(toDateInput(day)) ?? [];
            const luar = day.getMonth() !== cursor.getMonth();
            return (
              <div
                key={toDateInput(day)}
                role="button"
                tabIndex={0}
                className={`cal-cell ${luar ? "luar" : ""} ${isSameDay(day, today) ? "hari-ini" : ""} ${isSameDay(day, selected) ? "dipilih" : ""}`}
                onClick={() => setSelected(day)}
                onKeyDown={(e) => { if (e.key === "Enter") setSelected(day); }}
                aria-label={day.toLocaleDateString("id-ID", { day: "numeric", month: "long", year: "numeric" })}
              >
                <span className="cal-date">{day.getDate()}</span>
                {list.slice(0, 3).map((occurrence) => (
                  <span key={`${occurrence.eventId}-${occurrence.localStart}`} className="cal-chip"
                    role="button" tabIndex={0}
                    onClick={(e) => { e.stopPropagation(); setDetail(occurrence); setConfirm(false); setError(""); }}
                    onKeyDown={(e) => { if (e.key === "Enter") { e.stopPropagation(); setDetail(occurrence); } }}>
                    <span className="cal-dot" style={{ background: occurrence.color ?? "var(--accent)" }} />
                    {!occurrence.all_day && <span className="cal-chip-time">{jam(occurrence)}</span>}
                    <span className="cal-chip-title">{occurrence.title}</span>
                  </span>
                ))}
                {list.length > 3 && <span className="cal-more">+{list.length - 3} lagi</span>}
              </div>
            );
          })}
        </div>
      </div>

      <aside className="cal-agenda" aria-label="Agenda hari terpilih">
        <h3>{selected.toLocaleDateString("id-ID", { weekday: "long", day: "numeric", month: "long", year: "numeric" })}</h3>
        {hariIni.length === 0 && <p className="note">Tidak ada acara.</p>}
        {hariIni.map((occurrence) => (
          <button key={`${occurrence.eventId}-${occurrence.localStart}`} className="cal-agenda-item"
            onClick={() => { setDetail(occurrence); setConfirm(false); setError(""); }}>
            <span className="cal-dot" style={{ background: occurrence.color ?? "var(--accent)" }} />
            <span>
              <b>{occurrence.title}</b>
              <small>{occurrence.all_day ? "Sepanjang hari" : `${jam(occurrence)} · ${new Date(occurrence.endUtc).toLocaleTimeString("id-ID", { hour: "2-digit", minute: "2-digit" })}`}</small>
            </span>
          </button>
        ))}
      </aside>

      {detail && (
        <div className="overlay" onClick={() => setDetail(null)}>
          <div className="cal-dialog" role="dialog" aria-modal="true" aria-label="Rincian acara" onClick={(e) => e.stopPropagation()}>
            <h3>{detail.title}</h3>
            <p className="cal-line"><IconClock size={14} /> {rentangTeks(detail)}</p>
            {detail.recurring && <p className="note">Perubahan berlaku untuk seluruh seri.</p>}
            {error && <p className="error" role="alert">{error}</p>}
            <div className="cal-dialog-foot">
              <button className="btn-line" onClick={() => formUbah(detail)}>Ubah</button>
              {confirm ? (
                <>
                  <span className="note">Yakin hapus?</span>
                  <button className="btn-line danger" disabled={busy} onClick={() => void hapus(detail)}>Ya, hapus</button>
                  <button className="btn-line" onClick={() => setConfirm(false)}>Batal</button>
                </>
              ) : (
                <button className="btn-line" onClick={() => setConfirm(true)}><IconTrash size={14} /> Hapus</button>
              )}
              <span className="grow" />
              <button className="btn-dark" onClick={() => setDetail(null)}>Tutup</button>
            </div>
          </div>
        </div>
      )}

      {form && (
        <div className="overlay" onClick={() => setForm(null)}>
          <div className="cal-dialog" role="dialog" aria-modal="true" aria-label={form.id ? "Ubah acara" : "Acara baru"} onClick={(e) => e.stopPropagation()}>
            <h3>{form.id ? "Ubah acara" : "Acara baru"}</h3>
            <div className="field">
              <label htmlFor="ev-title">Judul</label>
              <input id="ev-title" value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} />
            </div>
            <label className="cal-check">
              <input type="checkbox" checked={form.allDay}
                onChange={(e) => {
                  const allDay = e.target.checked;
                  const end = new Date(`${form.startDate}T00:00:00`);
                  end.setDate(end.getDate() + 1);
                  setForm({ ...form, allDay, endDate: allDay ? toDateInput(end) : form.endDate, endTime: allDay ? "00:00" : form.endTime });
                }} />
              Semua hari
            </label>
            <div className="cal-row">
              <div className="field">
                <label htmlFor="ev-start">Mulai</label>
                <input id="ev-start" type="date" value={form.startDate} onChange={(e) => setForm({ ...form, startDate: e.target.value })} />
              </div>
              {!form.allDay && (
                <div className="field">
                  <label htmlFor="ev-start-time">Jam mulai</label>
                  <input id="ev-start-time" type="time" value={form.startTime} onChange={(e) => setForm({ ...form, startTime: e.target.value })} />
                </div>
              )}
            </div>
            <div className="cal-row">
              <div className="field">
                <label htmlFor="ev-end">Selesai</label>
                <input id="ev-end" type="date" value={form.endDate} onChange={(e) => setForm({ ...form, endDate: e.target.value })} />
              </div>
              {!form.allDay && (
                <div className="field">
                  <label htmlFor="ev-end-time">Jam selesai</label>
                  <input id="ev-end-time" type="time" value={form.endTime} onChange={(e) => setForm({ ...form, endTime: e.target.value })} />
                </div>
              )}
            </div>
            <div className="field">
              <label htmlFor="ev-loc">Lokasi</label>
              <input id="ev-loc" value={form.location} onChange={(e) => setForm({ ...form, location: e.target.value })} />
            </div>
            <div className="field">
              <label htmlFor="ev-desc">Deskripsi</label>
              <textarea id="ev-desc" rows={3} value={form.description} onChange={(e) => setForm({ ...form, description: e.target.value })} />
            </div>
            <div className="cal-row">
              <div className="field">
                <label htmlFor="ev-repeat">Ulangi</label>
                <select id="ev-repeat" value={form.repeat} onChange={(e) => setForm({ ...form, repeat: e.target.value })}>
                  {REPEAT_OPTIONS.map((o) => <option key={o.value} value={o.value}>{o.text}</option>)}
                </select>
              </div>
              {form.repeat !== "none" && (
                <div className="field">
                  <label htmlFor="ev-count">Berapa kali</label>
                  <input id="ev-count" type="number" min={1} max={500} value={form.repeatCount}
                    onChange={(e) => setForm({ ...form, repeatCount: e.target.value })} />
                </div>
              )}
            </div>
            <div className="cal-row">
              <div className="field">
                <label htmlFor="ev-cal">Kalender</label>
                <select id="ev-cal" value={form.calendarId} onChange={(e) => setForm({ ...form, calendarId: e.target.value })}>
                  {calendars.filter((c) => c.can_write).map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
                </select>
              </div>
              <div className="field">
                <label htmlFor="ev-zone">Zona waktu</label>
                <input id="ev-zone" value={form.timeZone} onChange={(e) => setForm({ ...form, timeZone: e.target.value })} />
              </div>
            </div>
            {error && <p className="error" role="alert">{error}</p>}
            <div className="cal-dialog-foot">
              <button className="btn-dark" disabled={busy} onClick={() => void simpan()}>Simpan</button>
              <button className="btn-line" disabled={busy} onClick={() => { setForm(null); setError(""); }}>Batal</button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

