import { useEffect, useRef } from "react";
import { t } from "../i18n";

export function Toast({ message, actionLabel, onAction, onDone, until }: {
  message: string;
  actionLabel?: string;
  onAction?: () => void;
  onDone: () => void;
  /** Kapan toast hilang (epoch ms). Kosong: 6 detik setelah muncul. */
  until?: number;
}) {
  // Induk sering digambar ulang; waktunya tidak boleh ikut mulai dari awal.
  const done = useRef(onDone);
  done.current = onDone;
  useEffect(() => {
    const timer = setTimeout(() => done.current(), until ? until - Date.now() : 6000);
    return () => clearTimeout(timer);
    // Pesan yang sama dengan tindakan baru (mis. dua kali mengarsipkan) adalah toast baru.
  }, [message, until, onAction]);

  return (
    <div className="toast" role="status" aria-live="polite">
      <span>{message}</span>
      {actionLabel && onAction && (
        <button className="link" onClick={onAction}>{actionLabel}</button>
      )}
      <button className="icon-btn" aria-label={t("Tutup pemberitahuan")} onClick={onDone}>×</button>
    </div>
  );
}
