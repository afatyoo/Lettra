import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { Occurrence } from "../data/backend";
import { WeekView } from "./WeekView";
import { weekDays } from "./calendarGrid";

const lokal = (h: number, m = 0) => new Date(2026, 11, 3, h, m);
const occ = (title: string, s: Date, e: Date): Occurrence => ({
  eventId: title, calendarId: "c", title, startUtc: s.toISOString(), endUtc: e.toISOString(), allDay: false, color: null, recurring: false, localStart: "",
});

describe("WeekView", () => {
  it("minggu punya 7 kolom dan hari punya 1 kolom", () => {
    const { container, rerender } = render(<WeekView days={weekDays(lokal(9))} events={[]} onOpen={() => {}} onSlot={() => {}} />);
    expect(container.querySelectorAll(".week-col")).toHaveLength(7);
    rerender(<WeekView days={[lokal(0)]} events={[]} onOpen={() => {}} onSlot={() => {}} />);
    expect(container.querySelectorAll(".week-col")).toHaveLength(1);
  });

  it("klik slot kosong memberi waktu dibulatkan ke 30 menit", () => {
    const onSlot = vi.fn();
    const { container } = render(<WeekView days={[lokal(0)]} events={[]} onOpen={() => {}} onSlot={onSlot} />);
    const col = container.querySelector(".week-col") as HTMLElement;
    col.getBoundingClientRect = () => ({ top: 0, left: 0, right: 100, bottom: 1152, width: 100, height: 1152, x: 0, y: 0, toJSON: () => ({}) });
    // 10:50 = 650 menit = 520 px (48 px per jam).
    fireEvent.click(col, { clientY: 520 });
    const at: Date = onSlot.mock.calls[0][0];
    expect([at.getHours(), at.getMinutes()]).toEqual([10, 30]);
  });

  it("klik acara membuka rincian, tidak membuat acara baru", () => {
    const onOpen = vi.fn();
    const onSlot = vi.fn();
    render(<WeekView days={[lokal(0)]} events={[occ("Rapat", lokal(9), lokal(10))]} onOpen={onOpen} onSlot={onSlot} />);
    fireEvent.click(screen.getByRole("button", { name: /Rapat/ }));
    expect(onOpen).toHaveBeenCalledTimes(1);
    expect(onSlot).not.toHaveBeenCalled();
  });
});
