import { useEffect } from "react";
import { t } from "../i18n";

export function Toast({ message, actionLabel, onAction, onDone }: {
  message: string;
  actionLabel?: string;
  onAction?: () => void;
  onDone: () => void;
}) {
  useEffect(() => {
    const timer = setTimeout(onDone, 6000);
    return () => clearTimeout(timer);
  }, [message, onDone]);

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
