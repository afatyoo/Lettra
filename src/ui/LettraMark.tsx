/** Logo Lettra: tiga huruf L sejajar. Warnanya mengikuti `color` induk. */
export function LettraMark({ size = 16 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="14 8 78 78" fill="none" stroke="currentColor" strokeWidth={7} strokeLinecap="square" aria-hidden="true">
      <path d="M20 14V80H86M34 14V66H86M48 14V52H86" />
    </svg>
  );
}
