import { useEffect, useState } from "react";
import { chosenTime, quickTimes, whenText } from "./snooze";
import { errorText } from "../locales/errors";
import { t } from "../i18n";
import "./snooze.css";

const two = (n: number) => String(n).padStart(2, "0");

/** Pilih kapan email kembali ke Kotak Masuk. `waiting`: email ini sedang ditunda, jadi bisa juga dikembalikan sekarang. */
export function SnoozeDialog({ waiting, onPick, onClose }: {
  waiting: boolean;
  onPick: (until: string | null) => Promise<void>;
  onClose: () => void;
}) {
  const [quick] = useState(() => quickTimes());
  const tomorrow = quick.find((q) => q.id === "besok")!.at;
  const [date, setDate] = useState(`${tomorrow.getFullYear()}-${two(tomorrow.getMonth() + 1)}-${two(tomorrow.getDate())}`);
  const [time, setTime] = useState("08:00");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  async function pick(at: Date | null) {
    setBusy(true);
    setError("");
    try {
      await onPick(at && at.toISOString());
      onClose();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  }
  function pickChosen() {
    const at = chosenTime(date, time);
    if (!at) { setError(t("Isi tanggal dan jam dulu.")); return; }
    if (at.getTime() <= Date.now()) { setError(t("Pilih waktu yang belum lewat.")); return; }
    void pick(at);
  }

  return (
    <div className="overlay" onClick={onClose}>
      <div className="cal-dialog" role="dialog" aria-modal="true" aria-label={t("Tunda email")} onClick={(e) => e.stopPropagation()}>
        <h3>{t("Tunda email")}</h3>
        <div className="snooze-quick">
          {quick.map((q, i) => (
            <button key={q.id} autoFocus={i === 0} disabled={busy} onClick={() => void pick(q.at)}><span>{q.label}</span><small>{whenText(q.at)}</small></button>
          ))}
        </div>
        <div className="field"><label htmlFor="snooze-date">{t("Tanggal")}</label><input id="snooze-date" type="date" value={date} onChange={(e) => { setDate(e.target.value); setError(""); }} /></div>
        <div className="field"><label htmlFor="snooze-time">{t("Jam")}</label><input id="snooze-time" type="time" value={time} onChange={(e) => { setTime(e.target.value); setError(""); }} /></div>
        <p className="note">{t("Tunda disimpan di komputer ini saja. Di perangkat lain email ini tetap terlihat di Kotak Masuk.")}</p>
        {error && <p className="error" role="alert">{error}</p>}
        <div className="cal-dialog-foot">
          <button className="btn-dark" disabled={busy} onClick={pickChosen}>{t("Tunda")}</button>
          {waiting && <button className="btn-line" disabled={busy} onClick={() => void pick(null)}>{t("Kembalikan sekarang")}</button>}
          <button className="btn-line" onClick={onClose}>{t("Batal")}</button>
        </div>
      </div>
    </div>
  );
}
