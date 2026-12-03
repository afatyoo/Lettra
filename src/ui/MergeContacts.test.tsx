import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { Backend, Contact } from "../data/backend";
import { MergeContacts } from "./MergeContacts";

const c = (id: string, name: string): Contact => ({ id, name, emails: [{ value: `${id}@x.test` }], phones: [], organization: "", addressBookId: "b" });

describe("MergeContacts", () => {
  it("memilih utama lalu gabung dua langkah", async () => {
    const mergeContacts = vi.fn(async () => c("2", "B"));
    const onMerged = vi.fn();
    render(<MergeContacts backend={{ mergeContacts } as unknown as Backend} groups={[[c("1", "A"), c("2", "B"), c("3", "C")]]} onClose={() => {}} onMerged={onMerged} />);
    fireEvent.click(screen.getAllByRole("radio")[1]);
    fireEvent.click(screen.getByRole("button", { name: "Gabungkan" }));
    expect(mergeContacts).not.toHaveBeenCalled();
    expect(screen.getByText("2 kontak lain akan dihapus. Lanjut?")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Ya, gabungkan" }));
    await waitFor(() => expect(mergeContacts).toHaveBeenCalledWith("2", ["1", "3"]));
    expect(onMerged).toHaveBeenCalled();
  });

  it("galat ditampilkan dan Esc menutup", async () => {
    const onClose = vi.fn();
    render(<MergeContacts backend={{ mergeContacts: vi.fn(async () => { throw "Offline"; }) } as unknown as Backend} groups={[[c("1", "A"), c("2", "B")]]} onClose={onClose} onMerged={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Gabungkan" }));
    fireEvent.click(screen.getByRole("button", { name: "Ya, gabungkan" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Offline");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });
});
