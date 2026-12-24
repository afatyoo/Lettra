import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { demoBackend, type Rule } from "../data/backend";
import { Mailbox } from "./Mailbox";

const rule = (id: string, actions: Rule["actions"]): Rule => ({ id, name: `Aturan ${id}`, enabled: true, matchAll: true, conditions: [{ field: "from", op: "contains", value: "bos" }], actions, stop: false });
const label = { kind: "label", slug: "proyek" } as const;

async function buka(rules: Rule[]) {
  const backend = demoBackend();
  await backend.sieveSave(rules, false);
  render(<Mailbox backend={backend} onAccount={() => {}} />);
  fireEvent.click(await screen.findByRole("button", { name: "Menu label Proyek" }));
  return backend;
}
const hapus = () => fireEvent.click(screen.getByText("Hapus", { selector: ".label-row .link" }));
const ya = () => fireEvent.click(screen.getByRole("button", { name: "Ya, hapus" }));

it("menu label tertutup saat pindah tampilan", async () => {
  render(<Mailbox backend={demoBackend()} onAccount={() => {}} />);
  fireEvent.click(await screen.findByRole("button", { name: "Label baru" }));
  expect(document.querySelector(".label-menu")).toBeTruthy();
  fireEvent.click(screen.getByTitle("Berbintang"));
  await waitFor(() => expect(document.querySelector(".label-menu")).toBeNull());
});

describe("hapus label yang dipakai aturan", () => {
  it("memberi tahu aturannya sebelum dan sesudah, dan mematikan yang kosong", async () => {
    const backend = await buka([rule("satu", [label, { kind: "flag" }]), rule("dua", [label]), rule("tiga", [{ kind: "markRead" }])]);
    hapus();
    expect(await screen.findByText("Dipakai 2 aturan: Aturan satu, Aturan dua. Tindakan labelnya ikut dihapus.")).toBeTruthy();
    expect(screen.getByText("Dimatikan karena tidak punya tindakan lain: Aturan dua.")).toBeTruthy();
    ya();
    expect(await screen.findByText(/^Label Proyek dihapus\. Aturan yang diubah: Aturan satu, Aturan dua\. Dimatikan/)).toBeTruthy();
    const { rules } = await backend.sieveGet();
    expect(rules.map((r) => [r.enabled, r.actions.length])).toEqual([[true, 1], [false, 0], [true, 1]]);
  });

  it("menekan tombol sebelum peringatan tampil belum menghapus apa pun", async () => {
    const backend = await buka([rule("satu", [label])]);
    const del = vi.spyOn(backend, "labelDelete");
    hapus();
    ya();
    await screen.findByText(/^Dipakai 1 aturan/);
    await waitFor(() => expect((screen.getByRole("button", { name: "Ya, hapus" }) as HTMLButtonElement).disabled).toBe(false));
    expect(del).not.toHaveBeenCalled();
    ya();
    await waitFor(() => expect(del).toHaveBeenCalledTimes(1));
  });

  it("aturan tidak bisa diperiksa: labelnya tidak dihapus dan sebabnya tampil", async () => {
    const backend = await buka([]);
    vi.spyOn(backend, "labelUses").mockRejectedValue("Server tidak menjawab");
    const del = vi.spyOn(backend, "labelDelete");
    hapus();
    ya();
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Server tidak menjawab"));
    expect(del).not.toHaveBeenCalled();
  });

  it("tanpa aturan langsung terhapus tanpa pemberitahuan", async () => {
    await buka([]);
    hapus();
    ya();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Menu label Proyek" })).toBeNull());
    expect(screen.queryByText(/^Label Proyek dihapus/)).toBeNull();
  });
});
