import { describe, expect, it } from "vitest";
import { defaultPort, defaultSmtpPort, isDefaultPort } from "./mailSetup";

describe("port bawaan IMAP/POP3/SMTP", () => {
  it("mengikuti protokol dan keamanan", () => {
    expect(defaultPort("imap", "tls")).toBe(993);
    expect(defaultPort("imap", "starttls")).toBe(143);
    expect(defaultPort("pop3", "tls")).toBe(995);
    expect(defaultPort("pop3", "none")).toBe(110);
    expect(defaultSmtpPort("tls")).toBe(465);
    expect(defaultSmtpPort("starttls")).toBe(587);
  });
  it("port isian sendiri tidak dianggap bawaan", () => {
    expect(isDefaultPort(993)).toBe(true);
    expect(isDefaultPort(2525)).toBe(false);
  });
});
