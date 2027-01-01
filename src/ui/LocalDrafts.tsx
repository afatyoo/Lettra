import { useEffect, useState } from "react";
import { IconFilePencil } from "@tabler/icons-react";
import { t } from "../i18n";
import { listDrafts, onDraftsChanged, openSealed, type DraftInfo } from "./draftStore";
import { shortTime } from "./format";

/** Email yang belum selesai ditulis, dari semua akun. Yang sedang terbuka di jendela tulis tidak ikut. */
export function LocalDrafts({ accounts, current, openId, collapsed, onExpand, onOpen, onDiscard }: {
  accounts: string[]; current: string; openId?: string; collapsed: boolean;
  onExpand: () => void; onOpen: (d: DraftInfo) => void; onDiscard: (d: DraftInfo) => void;
}) {
  const [list, setList] = useState<DraftInfo[]>([]);
  const all = [...new Set([current, ...accounts])].join("\n");
  useEffect(() => {
    const load = () => setList(listDrafts(all.split("\n")));
    load();
    // Draft yang terbuka berubah tiap ketikan dan memang tidak ditampilkan.
    return onDraftsChanged((id) => { if (id !== openId) load(); });
  }, [all, openId]);

  const shown = list.filter((d) => d.id !== openId);
  if (shown.length === 0) return null;
  const title = t("Belum selesai ditulis ({n})", { n: shown.length });
  if (collapsed) {
    return <button className="nav-item" title={title} aria-label={title} onClick={onExpand}><IconFilePencil size={17} /></button>;
  }
  return (
    <section className="outbox" aria-label={t("Draft di komputer ini")}>
      <b>{title}</b>
      {shown.map((d) => {
        if (d.locked) {
          return (
            <div key={`${d.account}|${d.id}`}>
              <span>{t("Draft terenkripsi")}</span>
              <small className="error">{t("Tidak bisa dibuka: kuncinya di penyimpanan kata sandi sistem tidak bisa dibaca.")}</small>
              <button className="link" onClick={() => void openSealed()}>{t("Coba lagi")}</button>
              <button className="link" aria-label={t("Buang draft {subject}", { subject: t("Draft terenkripsi") })} onClick={() => onDiscard(d)}>{t("Buang")}</button>
            </div>
          );
        }
        const subject = d.subject.trim() || t("(tanpa subjek)");
        return (
          <div key={`${d.account}|${d.id}`}>
            <span title={subject}>{subject}</span>
            <small>{d.to.trim() || t("Belum ada penerima")}</small>
            <small>{d.account === current ? "" : `${d.account} · `}{shortTime(d.savedAt)}</small>
            {d.unsaved && <small className="error">{t("Hilang kalau Lettra ditutup: penyimpanan penuh.")}</small>}
            <button className="link" aria-label={t("Lanjutkan draft {subject}", { subject })} onClick={() => onOpen(d)}>{t("Lanjutkan")}</button>
            <button className="link" aria-label={t("Buang draft {subject}", { subject })} onClick={() => onDiscard(d)}>{t("Buang")}</button>
          </div>
        );
      })}
    </section>
  );
}
