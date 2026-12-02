import { useEffect } from "react";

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
      <button className="icon-btn" aria-label="Tutup pemberitahuan" onClick={onDone}>×</button>
    </div>
  );
}
