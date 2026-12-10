import { t } from "../i18n";

/** Layar pembuka: tiga garis L logo Lettra digambar bergantian, garis terakhir berubah warna aksen,
 * lalu nama aplikasi bergeser masuk. Polanya mengikuti animasi logo Tavrena. */
export function Splash() {
  return (
    <div className="splash" role="status" aria-label={t("Membuka…")}>
      <div className="splash-brand">
        <svg className="splash-mark" width={72} height={72} viewBox="14 8 78 78" fill="none" strokeWidth={7} strokeLinecap="square" aria-hidden="true">
          <path className="splash-l splash-l1" d="M20 14V80H86" pathLength={1} />
          <path className="splash-l splash-l2" d="M34 14V66H86" pathLength={1} />
          <path className="splash-l splash-l3" d="M48 14V52H86" pathLength={1} />
        </svg>
        <span className="splash-word">Lettra</span>
      </div>
    </div>
  );
}
