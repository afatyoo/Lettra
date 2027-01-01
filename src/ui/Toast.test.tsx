import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { Toast } from "./Toast";

describe("Toast", () => {
  afterEach(() => vi.useRealTimers());

  it("menampilkan pesan dan memanggil onAction", () => {
    const onAction = vi.fn();
    render(<Toast message="Email dipindahkan ke Arsip." actionLabel="Urungkan" onAction={onAction} onDone={() => {}} />);
    expect(screen.getByText("Email dipindahkan ke Arsip.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Urungkan" }));
    expect(onAction).toHaveBeenCalled();
  });

  it("hilang setelah 6 detik", () => {
    vi.useFakeTimers();
    const onDone = vi.fn();
    render(<Toast message="Halo" onDone={onDone} />);
    expect(onDone).not.toHaveBeenCalled();
    act(() => { vi.advanceTimersByTime(6000); });
    expect(onDone).toHaveBeenCalled();
  });

  it("toast baru mengganti yang lama", () => {
    vi.useFakeTimers();
    const onDone = vi.fn();
    const { rerender } = render(<Toast message="Pertama" onDone={onDone} />);
    rerender(<Toast message="Kedua" onDone={onDone} />);
    act(() => { vi.advanceTimersByTime(6000); });
    expect(onDone).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Kedua")).toBeTruthy();
  });

  it("dengan batas waktu, hilang tepat waktunya walau digambar ulang", () => {
    vi.useFakeTimers();
    const onDone = vi.fn();
    const until = Date.now() + 10_000;
    const { rerender } = render(<Toast message="Mengirim" until={until} onDone={() => onDone()} />);
    act(() => { vi.advanceTimersByTime(7000); });
    rerender(<Toast message="Mengirim" until={until} onDone={() => onDone()} />);
    act(() => { vi.advanceTimersByTime(2999); });
    expect(onDone).not.toHaveBeenCalled();
    act(() => { vi.advanceTimersByTime(1); });
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it("pesan yang sama untuk tindakan berikutnya tampil penuh 6 detik", () => {
    vi.useFakeTimers();
    const onDone = vi.fn();
    const { rerender } = render(<Toast message="Email dipindahkan ke Arsip." actionLabel="Urungkan" onAction={() => {}} onDone={onDone} />);
    act(() => { vi.advanceTimersByTime(5000); });
    rerender(<Toast message="Email dipindahkan ke Arsip." actionLabel="Urungkan" onAction={() => {}} onDone={onDone} />);
    act(() => { vi.advanceTimersByTime(5999); });
    expect(onDone).not.toHaveBeenCalled();
    act(() => { vi.advanceTimersByTime(1); });
    expect(onDone).toHaveBeenCalledTimes(1);
  });
});
