import { invoke as rawInvoke, isTauri } from "@tauri-apps/api/core";
import { errorText } from "../locales/errors";

export type Security = "tls" | "starttls" | "none";
export type Protocol = "imap" | "pop3";
export type ServerConf = { host: string; port: number; security: Security; username: string; pinnedCert?: string };
export type MailConf = { protocol: Protocol; incoming: ServerConf; smtp: ServerConf; popDelete?: boolean };
export type Discovered = { conf: MailConf; source: "autoconfig" | "ispdb" | "srv" | "guess" };
/** null berarti berhasil. */
export type TestResult = { incoming: string | null; smtp: string | null };

export function defaultPort(protocol: Protocol, security: Security): number {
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
export type CertInfo = { der: string; fingerprint: string };
export const CERT_ERROR = "Sertifikat server tidak dipercaya. Sertifikat buatan sendiri atau nama server tidak cocok.";
export const fetchCert = (server: ServerConf, kind: "imap" | "pop3" | "smtp") => invoke<CertInfo>("mail_cert", { server, kind });
export type AddedAccount = { email: string; server: string };
export const addMailAccount = (email: string, conf: MailConf, password: string) => invoke<AddedAccount>("mail_add", { email, conf, password });
export const testMail = (conf: MailConf, password: string) => invoke<TestResult>("mail_test", { conf, password });
