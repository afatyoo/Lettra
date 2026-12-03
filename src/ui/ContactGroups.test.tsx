import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import type { Contact, ContactInput } from "../data/backend";
import { GroupForm, GroupView, groupAddresses, groupMembers } from "./ContactGroups";

const orang = (id: string, name: string, emails: string[] = []): Contact => ({
  id, uid: `u-${id}`, name, emails: emails.map((value) => ({ value })), phones: [], organization: "", addressBookId: "b", kind: "individual",
});
const people = [orang("1", "Budi", ["budi@x.test", "b2@x.test"]), orang("2", "Sari", ["sari@x.test"]), orang("3", "Andi")];
const grup: Contact = { id: "g", uid: "u-g", name: "Tim", emails: [], phones: [], organization: "", addressBookId: "b", kind: "group", members: ["u-1", "u-3", "u-hilang"] };

describe("ContactGroups", () => {
  it("anggota dan alamat email pertama tiap anggota", () => {
    const m = groupMembers(grup, people);
    expect(m.map((c) => c.name)).toEqual(["Budi", "Andi"]);
    expect(groupAddresses(m)).toEqual({ addresses: ["budi@x.test"], missing: ["Andi"] });
  });

  it("Kirim email ke grup memakai email pertama dan mencatat yang tanpa email", () => {
    const onCompose = vi.fn();
    const onOpen = vi.fn();
    render(<GroupView group={grup} people={people} busy={false} confirm={false} onOpen={onOpen} onCompose={onCompose} onEdit={() => {}} onConfirm={() => {}} onDelete={() => {}} />);
    expect(screen.getByText(/tidak ikut dikirimi: Andi/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Kirim email ke grup/ }));
    expect(onCompose).toHaveBeenCalledWith("budi@x.test");
    fireEvent.click(screen.getByRole("button", { name: /Budi/ }));
    expect(onOpen).toHaveBeenCalledWith(people[0]);
  });

  it("pemilih anggota: cari lalu centang", () => {
    const seen: ContactInput[] = [];
    function Wadah() {
      const [form, setForm] = useState<ContactInput>({ id: null, name: "Tim", emails: [], phones: [], organization: "", kind: "group", members: ["u-1"] });
      seen.push(form);
      return <GroupForm form={form} people={people} busy={false} error="" onChange={setForm} onSave={() => {}} onCancel={() => {}} />;
    }
    render(<Wadah />);
    expect(screen.getByText("Anggota (1)")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Cari anggota"), { target: { value: "sar" } });
    const pilihan = screen.getAllByRole("checkbox");
    expect(pilihan).toHaveLength(1);
    fireEvent.click(pilihan[0]);
    expect(seen[seen.length - 1].members).toEqual(["u-1", "u-2"]);
    expect(screen.getByText("Anggota (2)")).toBeTruthy();
  });
});
