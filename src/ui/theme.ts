/** Terapkan tema dan kepadatan ke elemen akar. */

export function applyTheme(value: string, root: HTMLElement = document.documentElement): void {
  if (value === "light" || value === "dark") root.setAttribute("data-theme", value);
  else root.removeAttribute("data-theme");
}

export function applyDensity(value: string, root: HTMLElement = document.documentElement): void {
  if (value === "compact") root.setAttribute("data-density", "compact");
  else root.removeAttribute("data-density");
}
