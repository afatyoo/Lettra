// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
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

async function sampaiTes(test: () => Promise<unknown>) {
  const server = { host: "mail.contoh.test", port: 993, security: "tls", username: "a@contoh.test" };
  invoke.mockReset();
  invoke.mockImplementation(async (cmd: string) => {
    if (cmd === "mail_discover") return { conf: { protocol: "imap", incoming: server, smtp: { ...server, port: 465 } }, source: "guess" };
    if (cmd === "mail_test") return test();
    return { email: "b@contoh.test", server: "imap://mail.contoh.test" };
  });
  render(<MailSetup onBack={() => {}} onAdded={() => {}} />);
  fireEvent.change(screen.getByLabelText("Alamat email"), { target: { value: "a@contoh.test" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "rahasia" } });
  fireEvent.click(screen.getByRole("button", { name: "Cari pengaturan server" }));
  fireEvent.click(await screen.findByRole("button", { name: "Tes koneksi" }));
}

it("hasil tes untuk password yang sudah diganti tidak dipakai", async () => {
  let lepas = () => {};
  await sampaiTes(() => new Promise((ok) => { lepas = () => ok({ incoming: null, smtp: null }); }));
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "lain" } });
  await act(async () => lepas());
  expect(screen.queryByRole("button", { name: "Tambah akun" })).toBeNull();
});

it("alamat yang diganti setelah tes ikut mengganti nama penggunanya dan harus dites lagi", async () => {
  await sampaiTes(async () => ({ incoming: null, smtp: null }));
  await screen.findByRole("button", { name: "Tambah akun" });
  fireEvent.change(screen.getByLabelText("Alamat email"), { target: { value: "b@contoh.test" } });
  expect(screen.queryByRole("button", { name: "Tambah akun" })).toBeNull();
  expect(screen.getAllByLabelText("Nama pengguna").map((x) => (x as HTMLInputElement).value)).toEqual(["b@contoh.test", "b@contoh.test"]);
});
