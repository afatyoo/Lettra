/** Warna teks yang terbaca di atas warna latar label. */
export function readableTextColor(hex: string): "#000000" | "#ffffff" {
  const bersih = hex.replace("#", "");
  if (bersih.length !== 6) return "#000000";
  const r = parseInt(bersih.slice(0, 2), 16);
  const g = parseInt(bersih.slice(2, 4), 16);
  const b = parseInt(bersih.slice(4, 6), 16);
  // Terang menurut persepsi (ITU-R BT.601).
  const terang = (r * 299 + g * 587 + b * 114) / 1000;
  return terang > 150 ? "#000000" : "#ffffff";
}

export const LABEL_COLORS = ["#4f6bed", "#2f9e6e", "#d9a200", "#d1435b", "#7c4dff", "#0aa3b8", "#8a6f00", "#5f6570"];
