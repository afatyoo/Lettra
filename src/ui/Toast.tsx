import { useEffect } from "react";
import { t } from "../i18n";

export function Toast({ message, actionLabel, onAction, onDone, duration = 6000 }: {
  message: string;
  actionLabel?: string;
  onAction?: () => void;
  onDone: () => void;
  duration?: number;
}) {
  useEffect(() => {
    const timer = setTimeout(onDone, duration);
    return () => clearTimeout(timer);
  }, [message, duration, onDone]);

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
