import { expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { Backend, Email } from "../data/backend";
import { ThreadItem } from "./ThreadItem";

const email = { id: "m2", threadId: "t", fromName: "Sari", fromEmail: "sari@contoh.test", to: "budi@contoh.test", cc: "", replyTo: "", subject: "Re: Rapat", preview: "Siap hadir", receivedAt: "2026-12-24T02:00:00Z", unread: true, flagged: false, hasAttachment: false, mailboxIds: [] } as Email;

it("isi balasan dimuat saat dibuka saja, lalu ditandai dibaca sekali", async () => {
  const open = vi.fn(async () => ({ html: "<p>Siap</p>", text: "Siap", attachments: [], hasRemote: false }));
  const onRead = vi.fn();
  render(<ThreadItem backend={{ open } as unknown as Backend} email={email} onOpen={vi.fn()} onRead={onRead} />);
  expect(open).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { expanded: false }));
  expect(await screen.findByTitle("Isi email")).toBeTruthy();
  expect(open).toHaveBeenCalledWith("m2", false);
  expect(onRead).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { expanded: true }));
  expect(screen.queryByTitle("Isi email")).toBeNull();
});
