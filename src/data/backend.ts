import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { folders as sampleFolders, labels as sampleLabels, messages as sampleMessages, type Label } from "./sample";

export type Folder = { id: string; name: string; role: string | null; unread: number; total: number };

export type Email = {
  id: string; threadId: string; fromName: string; fromEmail: string; to: string; cc: string; replyTo: string;
  subject: string; preview: string; receivedAt: string; unread: boolean; flagged: boolean;
  hasAttachment: boolean; mailboxIds: string[]; labels?: string[];
};

export type Attachment = { blobId: string; name: string; mime: string; size: number; cid?: string };
export type Opened = { html: string; text: string; links: string[]; hasRemote: boolean; attachments: Attachment[]; messageId: string };
export type Pending = { id: number; to: string; subject: string; error: string | null };
export type View = { mailbox: string | null; starred?: boolean; label?: string };
export type Snapshot = { folders: Folder[]; emails: Email[]; outbox: Pending[]; addresses: string[] };
export type Upload = { name: string; mime: string; data: string; blobId?: string };
export type Labeled = { value: string; label?: string | null };
export type Contact = { id: string; uid?: string; name: string; emails: Labeled[]; phones: Labeled[]; organization: string; addressBookId: string };
export type ContactInput = { id?: string | null; name: string; emails: Labeled[]; phones: Labeled[]; organization: string };
export type Capabilities = { contacts: boolean; calendars: boolean; vacation: boolean };
export type DraftPayload = { id: string | null; to: string; cc: string; bcc: string; subject: string; html: string; text: string; attachments: Upload[] };
export type Outgoing = { to: string; cc: string; bcc: string; subject: string; html: string; text: string; inReplyTo: string | null; attachments: Upload[] };
export type Status = { offline: boolean; needLogin: boolean; message: string | null };
export type Action = "flag" | "seen" | "move" | "destroy";

export interface Backend {
  account: string;
  server?: string;
  live: boolean;
  labels: Label[];
  snapshot(view: View, limit?: number): Promise<Snapshot>;
  subscribe(onChange: () => void, onStatus: (s: Status) => void): () => void;
  open(id: string, allowRemote: boolean): Promise<Opened>;
  action(kind: Action, id: string, value?: boolean, mailbox?: string): Promise<void>;
  send(message: Outgoing): Promise<void>;
  outbox(id: number, retry: boolean): Promise<void>;
  loadOlder(mailbox: string): Promise<number>;
  thread(threadId: string): Promise<Email[]>;
  saveDraft(draft: DraftPayload): Promise<string>;
  discardDraft(id: string): Promise<void>;
  capabilities(): Promise<Capabilities>;
  contacts(query?: string): Promise<Contact[]>;
  saveContact(input: ContactInput): Promise<Contact>;
  deleteContact(id: string): Promise<void>;
  search(query: string): Promise<Email[]>;
  saveAttachment(emailId: string, blobId: string): Promise<string>;
  openLink(url: string): Promise<void>;
  settings(): Promise<Record<string, string>>;
  setSetting(key: string, value: string): Promise<void>;
  sync(): Promise<void>;
  logout(): Promise<void>;
  version(): Promise<string>;
  openNotificationSettings(): Promise<void>;
}

export function liveBackend(account: string, server?: string): Backend {
  return {
    account,
    server,
    live: true,
    labels: [],
    snapshot: (v, limit) => invoke("snapshot", { mailbox: v.mailbox, starred: !!v.starred, limit: limit ?? null }),
    subscribe(onChange, onStatus) {
      const offs = [listen("changed", onChange), listen<Status>("status", (e) => onStatus(e.payload))];
      return () => offs.forEach((p) => p.then((off) => off()));
    },
    open: (id, allowRemote) => invoke("open_email", { id, allowRemote }),
    action: (kind, id, value, mailbox) => invoke("action", { kind, id, value, mailbox }),
    send: (message) => invoke("send_email", { message }),
    outbox: (id, retry) => invoke("outbox_action", { id, retry }),
    loadOlder: (mailbox) => invoke("load_older", { mailbox }),
    thread: (threadId) => invoke("thread_emails", { threadId }),
    saveDraft: (draft) => invoke("save_draft", { draft }),
    discardDraft: (id) => invoke("discard_draft", { id }),
    capabilities: () => invoke("capabilities"),
    contacts: (query) => invoke("contacts_list", { query: query ?? null }),
    saveContact: (input) => invoke("contact_save", { input }),
    deleteContact: (id) => invoke("contact_delete", { id }),
    search: (query) => invoke("search", { query }),
    saveAttachment: (emailId, blobId) => invoke("save_attachment", { emailId, blobId }),
    openLink: (url) => invoke("open_link", { url }),
    settings: () => invoke("settings"),
    setSetting: (key, value) => invoke("set_setting", { key, value }),
    sync: () => invoke("sync_now"),
    logout: () => invoke("logout"),
    version: () => invoke("app_version"),
    openNotificationSettings: () => invoke("open_notification_settings"),
  };
}

/** Data contoh di memori, dipakai untuk melihat tampilan di browser. */
export function demoBackend(): Backend {
  let emails: Email[] = sampleMessages.map((m) => ({
    id: m.id, threadId: m.subject.replace(/^Re: /, ""), fromName: m.from.name, fromEmail: m.from.email, to: m.to, cc: "", replyTo: "",
    subject: m.subject, preview: m.preview, receivedAt: m.date, unread: m.unread, flagged: m.flagged,
    hasAttachment: m.attachments.length > 0, mailboxIds: [m.folderId], labels: m.labels,
  }));
  let changed = () => {};
  const settings: Record<string, string> = {};
  let contacts: Contact[] = [
    { id: "k1", name: "Budi Santoso", emails: [{ value: "budi@contoh.test", label: "work" }], phones: [{ value: "+62 812 0000 0001" }], organization: "PT Contoh", addressBookId: "b" },
    { id: "k2", name: "Sari Wijaya", emails: [{ value: "sari@contoh.test", label: "work" }], phones: [], organization: "PT Contoh", addressBookId: "b" },
    { id: "k3", name: "Rina Kartika", emails: [{ value: "rina@contoh.test" }], phones: [{ value: "+62 811 0000 0003", label: "private" }], organization: "", addressBookId: "b" },
    { id: "k4", name: "Tim IT", emails: [{ value: "it@contoh.test", label: "work" }], phones: [], organization: "Kantor", addressBookId: "b" },
    { id: "k5", name: "Andi Pratama", emails: [{ value: "andi@contoh.test" }], phones: [], organization: "PT Lain", addressBookId: "b" },
  ];

  const searchContacts = (query?: string) => {
    const q = (query ?? "").trim().toLowerCase();
    const list = [...contacts].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
    if (!q) return list;
    return list.filter((c) => [c.name, c.organization, ...c.emails.map((e) => e.value), ...c.phones.map((p) => p.value)]
      .some((v) => v.toLowerCase().includes(q)));
  };
  const find = (id: string) => sampleMessages.find((m) => m.id === id);
  return {
    account: "uji@lettra.test",
    live: false,
    labels: sampleLabels,
    async snapshot(v, limit) {
      const mailbox = v.mailbox ?? "inbox";
      return {
        folders: sampleFolders.map((f) => ({
          ...f,
          unread: emails.filter((m) => m.mailboxIds.includes(f.id) && m.unread).length,
          total: emails.filter((m) => m.mailboxIds.includes(f.id)).length,
        })),
        emails: emails
          .filter((m) => (v.starred ? m.flagged : v.label ? m.labels?.includes(v.label) : m.mailboxIds.includes(mailbox)))
          .sort((a, b) => b.receivedAt.localeCompare(a.receivedAt))
          .slice(0, limit ?? 500),
        outbox: [],
        addresses: [...new Set(emails.map((m) => m.fromEmail))],
      };
    },
    subscribe(onChange) { changed = onChange; return () => { changed = () => {}; }; },
    async open(id) {
      const m = find(id)!;
      return {
        html: m.html, text: m.preview, links: [], hasRemote: false, messageId: "",
        attachments: m.attachments.map((a) => ({ blobId: a.name, name: a.name, mime: "", size: parseInt(a.size, 10) * 1024 })),
      };
    },
    async action(kind, id, value, mailbox) {
      emails = kind === "destroy" ? emails.filter((m) => m.id !== id) : emails.map((m) => m.id !== id ? m
        : kind === "flag" ? { ...m, flagged: !!value } : kind === "seen" ? { ...m, unread: !value } : { ...m, mailboxIds: [mailbox!] });
      changed();
    },
    async send() { throw "Mode contoh: email tidak dikirim."; },
    async outbox() {},
    async loadOlder() { return 0; },
    async thread(threadId) { return emails.filter((m) => m.threadId === threadId); },
    async saveDraft() { throw "Mode contoh: draft tidak disimpan ke server."; },
    async discardDraft() {},
    async capabilities() { return { contacts: true, calendars: true, vacation: true }; },
    async contacts(query) { return searchContacts(query); },
    async saveContact(input) {
      const id = input.id ?? `k${contacts.length + 1}`;
      const saved: Contact = { id, name: input.name, emails: input.emails, phones: input.phones, organization: input.organization, addressBookId: "b" };
      contacts = contacts.some((c) => c.id === id) ? contacts.map((c) => (c.id === id ? saved : c)) : [...contacts, saved];
      changed();
      return saved;
    },
    async deleteContact(id) { contacts = contacts.filter((c) => c.id !== id); changed(); },
    async search(q) {
      const s = q.toLowerCase();
      return emails.filter((m) => `${m.fromName} ${m.subject} ${m.preview}`.toLowerCase().includes(s));
    },
    async saveAttachment() { throw "Mode contoh: tidak ada berkas."; },
    async openLink() {},
    async settings() { return { ...settings }; },
    async setSetting(key, value) { if (value.trim()) settings[key] = value; else delete settings[key]; },
    async sync() {},
    async logout() {},
    async version() { return "contoh"; },
    async openNotificationSettings() { throw "Hanya tersedia di aplikasi Lettra."; },
  };
}
