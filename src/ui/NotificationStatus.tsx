import { useEffect, useState } from "react";
import type { Backend, NotificationPermission } from "../data/backend";
import { t } from "../i18n";

const TEXT: Record<NotificationPermission, string> = {
  unasked: "Lettra belum diizinkan menampilkan notifikasi.",
  denied: "Notifikasi Lettra dimatikan di pengaturan macOS, jadi email baru dan pengingat tidak akan muncul.",
  quiet: "Notifikasi diizinkan, tetapi bannernya dimatikan di pengaturan macOS. Pemberitahuan hanya masuk ke Pusat Notifikasi.",
  allowed: "Notifikasi diizinkan.",
};

/** Izin notifikasi macOS. Dicek berulang karena diubah di luar Lettra. */
export function NotificationStatus({ backend }: { backend: Backend }) {
  const [state, setState] = useState<NotificationPermission | null>(null);
  useEffect(() => {
    let on = true;
    const check = () => backend.notificationPermission(false).then((s) => { if (on) setState(s); }, () => {});
    void check();
    const timer = setInterval(check, 2000);
    return () => { on = false; clearInterval(timer); };
  }, [backend]);
  if (!state) return null;
  return (
    <>
      <p className={state === "allowed" ? "note" : "error"} role="status">{t(TEXT[state])}</p>
      {state === "unasked" && (
        <button className="btn-line inline" onClick={() => void backend.notificationPermission(true).catch(() => {})}>{t("Izinkan notifikasi")}</button>
      )}
    </>
  );
}
