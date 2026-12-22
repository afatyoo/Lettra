import { describe, expect, it } from "vitest";
import type { Email } from "../data/backend";
import { NOTE_TEXT_MAX, noteFromEmail, taskFromEmail } from "./emailPim";

const mail = (over: Partial<Email> = {}): Email => ({
  id: "m1", threadId: "t", fromName: "Budi", fromEmail: "budi@contoh.test", to: "", cc: "", replyTo: "", subject: "Penawaran <proyek>",
  preview: "", receivedAt: "2026-12-01T03:00:00Z", unread: false, flagged: false, hasAttachment: false, mailboxIds: ["inbox"], ...over,
});

describe("tugas dan catatan dari email", () => {
  it("tugas: judul subjek, catatan pengirim, Message-ID tanpa kurung", () => {
    const t = taskFromEmail(mail(), "<a@b.test>");
    expect(t.title).toBe("Penawaran <proyek>");
    expect(t.notes).toMatch(/^Dari: Budi <budi@contoh\.test>, /);
    expect(t.emailId).toBe("a@b.test");
    expect(taskFromEmail(mail({ subject: " " }), "").emailId).toBeNull();
  });

  it("catatan: teks di-escape, baris pertama subjek, dibatasi", () => {
    const n = noteFromEmail(mail(), "Halo <script>x</script>\n\n\n\nSalam & terima kasih");
    expect(n.html.startsWith("<div>Penawaran &lt;proyek&gt;</div><div>Dari: Budi")).toBe(true);
    expect(n.html).toContain("<div>Halo &lt;script&gt;x&lt;/script&gt;</div><div><br></div><div>Salam &amp; terima kasih</div>");
    expect(n.html).not.toContain("<script>");
    expect(n.html.split("<div><br></div>").length).toBe(3);
    const big = noteFromEmail(mail(), "a".repeat(NOTE_TEXT_MAX + 500));
    expect(big.html.length).toBeLessThan(NOTE_TEXT_MAX + 400);
    expect(big.html).toContain("…");
  });
});
