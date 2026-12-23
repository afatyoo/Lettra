import { useState } from "react";
import { IconCalendarEvent } from "@tabler/icons-react";
import type { Backend, InvitationInfo } from "../data/backend";
import { locale, t } from "../i18n";
import { translateRust } from "../locales/errors";

export const STATUS_TEXT: Record<string, string> = {
  accepted: "Menerima",
  tentative: "Mungkin",
  declined: "Menolak",
  "needs-action": "Menunggu",
};

const CHOICES: { status: string; label: string }[] = [
  { status: "accepted", label: "Terima" },
  { status: "tentative", label: "Mungkin" },
  { status: "declined", label: "Tolak" },
];

/** Durasi ISO 8601 sederhana (PnDTnHnM) ke menit. */
export function durationMinutes(d: string): number {
  const m = /^P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$/i.exec(d.trim());
  if (!m) return 60;
  const [, w, day, h, min] = m;
  return (Number(w ?? 0) * 7 + Number(day ?? 0)) * 1440 + Number(h ?? 0) * 60 + Number(min ?? 0);
}

/** "Kamis, 10 Desember 2026 · 09.00–10.00 (Asia/Jakarta)". Waktu ditampilkan sesuai zona undangan. */
export function invitationTime(inv: Pick<InvitationInfo, "startLocal" | "duration" | "allDay" | "timeZone">): string {
  const start = new Date(inv.startLocal.length === 16 ? `${inv.startLocal}:00` : inv.startLocal);
  if (Number.isNaN(start.getTime())) return inv.startLocal;
  const tanggal = start.toLocaleDateString(locale(), { weekday: "long", day: "numeric", month: "long", year: "numeric" });
  if (inv.allDay) return t("{tanggal} · sepanjang hari", { tanggal });
  const end = new Date(start.getTime() + durationMinutes(inv.duration) * 60000);
  const jam = (d: Date) => `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  const zona = inv.timeZone ? ` (${inv.timeZone})` : "";
  return `${tanggal} · ${jam(start)}–${jam(end)}${zona}`;
}

export function Invitation({ backend, invitation, onShowCalendar }: {
  backend: Backend;
  invitation: InvitationInfo;
  onShowCalendar?: (dateLocal: string) => void;
}) {
  const [status, setStatus] = useState<string | null>(invitation.myStatus);
  const [answered, setAnswered] = useState(!!invitation.myStatus && invitation.myStatus !== "needs-action");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  if (invitation.error) {
    return (
      <div className="invite" role="group" aria-label={t("Undangan")}>
        <IconCalendarEvent size={20} />
        <div className="invite-main">
          <b>{invitation.title || t("Undangan kalender")}</b>
          <p className="error" role="alert">{t("Undangan tidak bisa dibaca:")}{" "}{translateRust(invitation.error)}</p>
        </div>
      </div>
    );
  }

  const cancelled = invitation.method === "cancel";

  async function jawab(next: string) {
    setBusy(true);
    setError("");
    try {
      await backend.invitationRespond(invitation.blobId, next);
      setStatus(next);
      setAnswered(true);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="invite" role="group" aria-label={t("Undangan")}>
      <IconCalendarEvent size={20} />
      <div className="invite-main">
        <b>{invitation.title || t("(tanpa judul)")}</b>
        <span>{invitationTime(invitation)}</span>
        {invitation.location && <span>{invitation.location}</span>}
        {invitation.organizer && <span>{t("Penyelenggara:")}{" "}{invitation.organizer}</span>}
        {cancelled ? (
          <p className="note">{t("Acara dibatalkan oleh penyelenggara.")}</p>
        ) : invitation.method === "request" && (
          <>
            <div className="invite-actions">
              {CHOICES.map((c) => (
                <button key={c.status} className={status === c.status && answered ? "btn-dark" : "btn-line"} aria-pressed={status === c.status && answered}
                  disabled={busy} onClick={() => void jawab(c.status)}>{t(c.label)}</button>
              ))}
            </div>
            {answered && status && (
              <p className="note">
                
                {t("Balasan Anda:")}{" "}{STATUS_TEXT[status] ? t(STATUS_TEXT[status]) : status}
                {onShowCalendar && <>{" · "}<button className="link" onClick={() => onShowCalendar(invitation.startLocal)}>{t("Lihat di kalender")}</button></>}
              </p>
            )}
          </>
        )}
        {error && <p className="error" role="alert">{error}</p>}
      </div>
    </div>
  );
}
