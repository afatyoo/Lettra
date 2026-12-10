import { invoke as rawInvoke, isTauri } from "@tauri-apps/api/core";
import { errorText } from "../locales/errors";

export type Security = "tls" | "starttls" | "none";
export type Protocol = "imap" | "pop3" | "ews";
export type ServerConf = { host: string; port: number; security: Security; username: string; pinnedCert?: string };
export type MailConf = { protocol: Protocol; incoming: ServerConf; smtp: ServerConf; popDelete?: boolean; ewsUrl?: string };
export type Discovered = { conf: MailConf; source: "autoconfig" | "ispdb" | "srv" | "guess" };
/** null berarti berhasil. */
export type TestResult = { incoming: string | null; smtp: string | null };

export function defaultPort(protocol: Protocol, security: Security): number {
  if (protocol === "ews") return 443;
  if (protocol === "imap") return security === "tls" ? 993 : 143;
  return security === "tls" ? 995 : 110;
}

export function defaultSmtpPort(security: Security): number {
  return security === "tls" ? 465 : security === "starttls" ? 587 : 25;
}

/** Port yang masih bawaan ikut berganti saat jenis keamanan atau protokol diganti; port isian sendiri dibiarkan. */
export function isDefaultPort(port: number): boolean {
  return [993, 143, 995, 110, 465, 587, 25].includes(port);
}

function invoke<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
  if (!isTauri()) return Promise.reject("Pengaturan IMAP/POP3 hanya bisa dari aplikasi Lettra.");
  return rawInvoke<T>(cmd, args).catch((e: unknown) => { throw errorText(e); });
}

export const discoverMail = (email: string) => invoke<Discovered>("mail_discover", { email });
export type EwsFound = { conf: MailConf; source: "autodiscover" | "guess" | "none" };
export const discoverEws = (email: string, password: string) => invoke<EwsFound>("mail_ews_discover", { email, password });
/** Alamat EWS jadi ServerConf penerimaan: host dari URL, port 443. */
/** "mail.contoh.test" menjadi "https://mail.contoh.test/EWS/Exchange.asmx" (sama dengan Rust). */
export function normalizeEwsUrl(input: string): string {
  const t = input.trim().replace(/\/+$/, "");
  if (!t) return "";
  const full = t.includes("://") ? t : `https://${t}`;
  try {
    const u = new URL(full);
    return u.pathname === "/" || u.pathname === "" ? `${full.replace(/\/+$/, "")}/EWS/Exchange.asmx` : full;
  } catch {
    return full;
  }
}
export function withEwsUrl(conf: MailConf, url: string): MailConf {
  let host = conf.incoming.host;
  try { host = new URL(normalizeEwsUrl(url)).hostname; } catch { /* biarkan, validasi di Rust */ }
  const pinnedCert = host === conf.incoming.host ? conf.incoming.pinnedCert : undefined;
  return { ...conf, ewsUrl: url, incoming: { ...conf.incoming, host, port: 443, security: "tls", pinnedCert } };
}
export type CertInfo = { der: string; fingerprint: string };
export const CERT_ERROR = "Sertifikat server tidak dipercaya. Sertifikat buatan sendiri atau nama server tidak cocok.";
export const fetchCert = (server: ServerConf, kind: "imap" | "pop3" | "smtp") => invoke<CertInfo>("mail_cert", { server, kind });
export type AddedAccount = { email: string; server: string };
export const addMailAccount = (email: string, conf: MailConf, password: string) => invoke<AddedAccount>("mail_add", { email, conf, password });
export const testMail = (conf: MailConf, password: string) => invoke<TestResult>("mail_test", { conf, password });
