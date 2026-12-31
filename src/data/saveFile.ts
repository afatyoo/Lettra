import { invoke, isTauri } from "@tauri-apps/api/core";
import { errorText } from "../locales/errors";

/** Simpan berkas ke folder Unduhan dan kembalikan lokasinya. Webview aplikasi menolak unduhan biasa; di browser (mode contoh) hasilnya null. */
export async function saveFile(name: string, dataBase64: string): Promise<string | null> {
  if (isTauri()) return invoke<string>("save_file", { name, dataBase64 }).catch((e: unknown) => { throw errorText(e); });
  const bytes = Uint8Array.from(atob(dataBase64), (c) => c.charCodeAt(0));
  // Tipe umum, supaya berkas HTML atau SVG tidak pernah dibuka di dalam aplikasi.
  const url = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
  return null;
}
