import { useState } from "react";
import { t } from "../i18n";
import { toDateInput } from "./calendarGrid";
import { pickedTime, quickTimes, scheduleLabel } from "./schedule";

/** Panel jadwal kirim di jendela tulis. Tanggal dan jam memakai pemilih bersama (Pickers). */
export function ScheduleMenu({ value, onPick, onClose }: { value: string | null; onPick: (iso: string | null) => void; onClose: () => void }) {
  const start = value ? new Date(value) : quickTimes()[0].at;
  const [date, setDate] = useState(toDateInput(start));
  const [time, setTime] = useState(`${String(start.getHours()).padStart(2, "0")}:${String(start.getMinutes()).padStart(2, "0")}`);
  const [error, setError] = useState("");

  function pick(at: Date | null) {
    if (!at) { setError(t("Pilih tanggal dan jam dulu.")); return; }
    if (at.getTime() <= Date.now()) { setError(t("Waktu kirim sudah lewat. Pilih waktu lain.")); return; }
    onPick(at.toISOString());
  }

  return (
    <div className="compose-panel" role="group" aria-label={t("Jadwalkan kirim")}
      onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } }}>
      <div className="compose-panel-row">
        {quickTimes().map((q) => (
          <button key={q.id} type="button" className="btn-line" title={scheduleLabel(q.at.toISOString())} onClick={() => pick(q.at)}>
            {q.id === "tomorrow" ? t("Besok 08.00") : t("Senin 08.00")}
          </button>
        ))}
        {value && <button type="button" className="btn-line" onClick={() => onPick(null)}>{t("Batalkan jadwal")}</button>}
      </div>
      <form className="compose-panel-row" noValidate onSubmit={(e) => { e.preventDefault(); pick(pickedTime(date, time)); }}>
        <input type="date" aria-label={t("Tanggal kirim")} value={date} min={toDateInput(new Date())} onChange={(e) => { setDate(e.target.value); setError(""); }} />
        <input type="time" aria-label={t("Jam kirim")} value={time} onChange={(e) => { setTime(e.target.value); setError(""); }} />
        <button type="submit" className="btn-line">{t("Pakai waktu ini")}</button>
      </form>
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  );
}
