import { demoBackend, liveBackend, type AccountInfo, type Backend } from "../data/backend";

/** Backend untuk akun berikutnya, atau null bila tidak ada akun tersisa (kembali ke layar masuk). */
export function nextAfterLogout(next: AccountInfo | null, live: boolean): Backend | null {
  if (!next) return null;
  return live ? liveBackend(next.email, next.server) : demoBackend(next.email);
}
