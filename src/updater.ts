// Pembaruan otomatis lewat tauri-plugin-updater. Daftar versinya (latest.json, atau beta.json
// untuk yang ikut versi beta) diambil dari rilis GitHub bertag "updater"
// (lihat .github/workflows/updater.yml dan src-tauri/src/updates.rs), lalu paket baru diunduh,
// dicek tanda tangannya dengan kunci publik di tauri.conf.json, dan dipasang.

export type AvailableUpdate = {
  version: string;
  /** Unduh dan pasang, lalu mulai ulang aplikasi. onProgress menerima 0 sampai 1, atau null bila ukurannya tidak diketahui. */
  install: (onProgress?: (fraction: number | null) => void) => Promise<void>;
};

const LAST_CHECK = "lettra.updateCheckedAt";
const BETA = "lettra.updateBeta";
/** Pilihan versi beta berubah: tawaran pembaruan yang sedang tampil tidak berlaku lagi. */
export const BETA_CHANGED = "lettra:update-beta";
const INTERVAL_MS = 12 * 60 * 60 * 1000;

export function followsBeta(): boolean {
  return localStorage.getItem(BETA) === "on";
}

export function setFollowsBeta(on: boolean): void {
  if (on) localStorage.setItem(BETA, "on"); else localStorage.removeItem(BETA);
  window.dispatchEvent(new Event(BETA_CHANGED));
}

export function inDesktopApp(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** Di Linux, Lettra yang dipasang dari repo diperbarui oleh pengelola paket sistem. */
export async function updatesFromRepo(): Promise<boolean> {
  if (!inDesktopApp()) return false;
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<boolean>("updates_from_repo").catch(() => false);
}

export async function checkForUpdate(): Promise<AvailableUpdate | null> {
  if (!inDesktopApp() || await updatesFromRepo()) return null;
  const { invoke } = await import("@tauri-apps/api/core");
  const beta = followsBeta();
  const found = await invoke<ConstructorParameters<typeof import("@tauri-apps/plugin-updater").Update>[0] | null>("check_update", { beta });
  localStorage.setItem(LAST_CHECK, String(Date.now()));
  // Pilihannya bisa berubah selagi memeriksa.
  if (!found || beta !== followsBeta()) return null;
  const { Update } = await import("@tauri-apps/plugin-updater");
  const update = new Update(found);
  return {
    version: update.version,
    install: async (onProgress) => {
      let total = 0;
      let done = 0;
      await update.downloadAndInstall((event) => {
        if (event.event === "Started") total = event.data.contentLength ?? 0;
        if (event.event === "Progress") {
          done += event.data.chunkLength;
          onProgress?.(total ? Math.min(done / total, 1) : null);
        }
      });
      const { relaunch } = await import("@tauri-apps/plugin-process");
      await relaunch();
    },
  };
}

/** Cek di latar belakang paling sering sekali per 12 jam. */
export function dueForCheck(now = Date.now()): boolean {
  const last = Number(localStorage.getItem(LAST_CHECK) ?? 0);
  return !last || now - last >= INTERVAL_MS;
}
