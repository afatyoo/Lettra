// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { CERT_ERROR, type MailConf } from "../data/mailSetup";
import { MailSetup } from "./MailSetup";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));
afterEach(cleanup);

it("sertifikat yang dipercaya langsung dites lagi, tanpa klik Tes koneksi", async () => {
  const server = { host: "mail.contoh.test", port: 993, security: "tls", username: "a@contoh.test" };
  invoke.mockImplementation(async (cmd: string, args: { conf: MailConf }) => {
    if (cmd === "mail_discover") return { conf: { protocol: "imap", incoming: server, smtp: { ...server, port: 465 } }, source: "guess" };
    if (cmd === "mail_cert") return { der: "DER", fingerprint: "AA:BB" };
    if (cmd === "mail_test") return { incoming: args.conf.incoming.pinnedCert ? null : CERT_ERROR, smtp: args.conf.smtp.pinnedCert ? null : CERT_ERROR };
  });
  render(<MailSetup onBack={() => {}} onAdded={() => {}} />);
  fireEvent.change(screen.getByLabelText("Alamat email"), { target: { value: "a@contoh.test" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "rahasia" } });
  fireEvent.click(screen.getByRole("button", { name: "Cari pengaturan server" }));
  fireEvent.click(await screen.findByRole("button", { name: "Tes koneksi" }));
  for (const left of [2, 1]) {
    const check = await screen.findAllByRole("button", { name: "Periksa sertifikat server ini" });
    expect(check).toHaveLength(left);
    fireEvent.click(check[0]);
    fireEvent.click(await screen.findByRole("button", { name: "Percayai sertifikat ini" }));
  }
  await screen.findByRole("button", { name: "Tambah akun" });
});
