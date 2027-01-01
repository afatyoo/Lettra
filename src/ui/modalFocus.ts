const MODAL = '[aria-modal="true"]';
const CAN_FOCUS = 'a[href], button:not(:disabled), input:not(:disabled):not([type=hidden]), select:not(:disabled), textarea:not(:disabled), [contenteditable="true"], iframe, [tabindex]:not([tabindex="-1"])';

const topModal = () => [...document.querySelectorAll<HTMLElement>(MODAL)].at(-1) ?? null;
const controls = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>(CAN_FOCUS)].filter((x) => !x.hidden && !x.closest("[hidden]"));

/**
 * Fokus keyboard semua dialog modal, dipasang sekali untuk seluruh aplikasi: dialog yang baru terbuka mendapat
 * fokus, Tab tidak keluar dari dialog, dan setelah ditutup fokus kembali ke tempat semula.
 */
export function watchModals(): () => void {
  let modal = topModal();
  /** Fokus terakhir di tiap dialog, dan di halaman (body). */
  const last = new Map<HTMLElement, HTMLElement>();
  const placeOf = (el: Element) => el.closest<HTMLElement>(MODAL) ?? document.body;
  let tab: "next" | "back" | null = null;

  const onKey = (e: KeyboardEvent) => { tab = e.key === "Tab" ? (e.shiftKey ? "back" : "next") : null; };
  const onKeyUp = () => { tab = null; };
  const onIn = (e: FocusEvent) => {
    const el = e.target as HTMLElement;
    const inside = topModal();
    // Hanya Tab yang ditahan: dialog sendiri boleh memindahkan fokus saat ditutup.
    if (tab && inside && !inside.contains(el)) {
      const list = controls(inside);
      (tab === "back" ? list.at(-1) : list[0])?.focus();
      return;
    }
    last.set(placeOf(el), el);
  };
  // Klik di tempat kosong melepas fokus; setelah itu tidak ada yang perlu dikembalikan.
  const onOut = (e: FocusEvent) => { if (!e.relatedTarget && document.hasFocus()) last.delete(placeOf(e.target as Element)); };
  const check = () => {
    const now = topModal();
    if (now === modal) return;
    const closed = modal && !modal.isConnected;
    modal = now;
    for (const place of last.keys()) if (!place.isConnected) last.delete(place);
    const active = document.activeElement;
    if (now?.contains(active)) return;
    const back = closed ? last.get(now ?? document.body) : null;
    // Yang ditutup sudah menaruh fokusnya sendiri, misalnya ke jendela tulis.
    if (!now && active && active !== document.body) return;
    if (back?.isConnected) back.focus({ preventScroll: true });
    else if (now) controls(now)[0]?.focus({ preventScroll: true });
  };
  const seen = new MutationObserver(check);
  seen.observe(document.body, { childList: true, subtree: true });
  document.addEventListener("keydown", onKey, true);
  document.addEventListener("keyup", onKeyUp, true);
  document.addEventListener("focusin", onIn);
  document.addEventListener("focusout", onOut);
  return () => {
    seen.disconnect();
    document.removeEventListener("keydown", onKey, true);
    document.removeEventListener("keyup", onKeyUp, true);
    document.removeEventListener("focusin", onIn);
    document.removeEventListener("focusout", onOut);
  };
}
