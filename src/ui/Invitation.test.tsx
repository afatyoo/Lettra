import { describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, InvitationInfo } from "../data/backend";
import { Invitation, durationMinutes } from "./Invitation";

const dasar: InvitationInfo = {
  blobId: "b1", uid: "u1", title: "Rapat proyek", startLocal: "2026-12-10T09:00:00", timeZone: "Asia/Jakarta", duration: "PT1H", allDay: false,
  location: "Ruang 3", organizer: "budi@contoh.test", method: "request", myStatus: "needs-action", myParticipantId: "p1",
  alreadyInCalendar: false, eventId: null, error: null,
};

function setup(inv: Partial<InvitationInfo> = {}, respond = vi.fn(async () => ({}))) {
  const backend = { invitationRespond: respond } as unknown as Backend;
  const onShow = vi.fn();
  render(<Invitation backend={backend} invitation={{ ...dasar, ...inv }} onShowCalendar={onShow} />);
  return { respond, onShow };
}

describe("Invitation", () => {
  it("tombol memanggil invitationRespond dengan status yang benar", async () => {
    const { respond, onShow } = setup();
    expect(screen.getByText("Penyelenggara: budi@contoh.test")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Mungkin" }));
    await waitFor(() => expect(respond).toHaveBeenCalledWith("b1", "tentative"));
    expect(await screen.findByText(/Balasan Anda: Mungkin/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Terima" }));
    await waitFor(() => expect(respond).toHaveBeenLastCalledWith("b1", "accepted"));
    fireEvent.click(screen.getByRole("button", { name: "Tolak" }));
    await waitFor(() => expect(respond).toHaveBeenLastCalledWith("b1", "declined"));
    expect(screen.getByRole("button", { name: "Tolak" }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Lihat di kalender" }));
    expect(onShow).toHaveBeenCalledWith("2026-12-10T09:00:00");
  });

  it("pembatalan tidak punya tombol", () => {
    setup({ method: "cancel" });
    expect(screen.getByText("Acara dibatalkan oleh penyelenggara.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Terima" })).toBeNull();
  });

  it("balasan dari peserta dan undangan buatan sendiri tidak punya tombol", () => {
    for (const method of ["reply", "publish"]) {
      setup({ method, myStatus: null });
      expect(screen.queryByRole("button", { name: "Terima" })).toBeNull();
      cleanup();
    }
  });

  it("galat dari server ditampilkan dan galat baca undangan juga", async () => {
    setup({}, vi.fn(async () => { throw "Anda tidak tercantum sebagai peserta."; }));
    fireEvent.click(screen.getByRole("button", { name: "Terima" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Anda tidak tercantum sebagai peserta.");
  });

  it("undangan yang gagal dibaca menampilkan pesan tanpa tombol", () => {
    setup({ error: "Offline" });
    expect(screen.getByRole("alert").textContent).toContain("Offline");
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("sudah dijawab sebelumnya langsung menampilkan balasan", () => {
    setup({ alreadyInCalendar: true, myStatus: "accepted", eventId: "e1" });
    expect(screen.getByText(/Balasan Anda: Menerima/)).toBeTruthy();
  });

  it("durationMinutes", () => {
    expect(durationMinutes("PT1H30M")).toBe(90);
    expect(durationMinutes("P1D")).toBe(1440);
    expect(durationMinutes("aneh")).toBe(60);
  });
});
