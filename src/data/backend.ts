import { invoke as rawInvoke } from "@tauri-apps/api/core";
import { errorText, translateRust } from "../locales/errors";
import { listen } from "@tauri-apps/api/event";
import { folders as sampleFolders, messages as sampleMessages, workMessages, type Label } from "./sample";
import { demoTasks } from "./demoTasks";
import { demoNotes } from "./demoNotes";
import type { NotesApi, TasksApi } from "./pim";
import { getLang, t } from "../i18n";

/** Panggil perintah Rust; pesan error diterjemahkan ke bahasa antarmuka. */
function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return rawInvoke<T>(cmd, args).catch((e: unknown) => { throw errorText(e); });
}

export type Folder = { id: string; name: string; role: string | null; unread: number; total: number; depth?: number; path?: string };

export type Email = {
  id: string; threadId: string; fromName: string; fromEmail: string; to: string; cc: string; replyTo: string;
  subject: string; preview: string; receivedAt: string; unread: boolean; flagged: boolean;
  hasAttachment: boolean; /** Isinya terenkripsi, jadi tanpa pratinjau. */ encrypted?: boolean; size?: number; mailboxIds: string[]; labels?: string[]; keywords?: string[];
};

export type Attachment = { blobId: string; name: string; mime: string; size: number; cid?: string };
export type Opened = { html: string; text: string; hasRemote: boolean; attachments: Attachment[]; messageId: string; receiptRequested?: boolean; unsubscribe?: { url: string; oneClick: boolean } | null; linkPairs?: { text: string; href: string }[]; invitations?: InvitationInfo[]; protection?: Protection | null; /** Subjek asli yang ikut dienkripsi. */ subject?: string | null };
export type CryptMethod = "pgp" | "smime";
/** Kunci OpenPGP atau sertifikat S/MIME. `id` adalah sidik jarinya. */
export type EmailKey = { id: string; kind: CryptMethod; name: string; emails: string[]; created: string; expires: string | null; issuer: string; mine: boolean; revoked: boolean; expired: boolean; canEncrypt: boolean; canSign: boolean; /** Tahan komputer kuantum. */ postQuantum?: boolean };
export type Protection = { method: CryptMethod; encrypted: boolean; opened: boolean; signature: "none" | "valid" | "unverified" | "unknownKey" | "mismatch" | "invalid"; signer: string; fingerprint: string; problem: string | null; /** Kunci pengirim yang belum disimpan. */ offer: EmailKey | null };
export type Protect = { method: CryptMethod; sign: boolean; encrypt: boolean };
/** Yang bisa dipakai untuk satu email. `missing`: penerima yang belum punya kunci. */
/** Hasil mencari kunci satu penerima di domain emailnya. `changed`: pernah ada kunci lain untuk alamat ini. */
export type KeyFound = { email: string; key: EmailKey | null; changed: boolean; problem: string | null };
export type CryptChoice = { method: CryptMethod; canSign: boolean; canEncrypt: boolean; missing: string[]; /** Semua kunci untuk email ini tahan komputer kuantum. */ postQuantum?: boolean };
export type InvitationInfo = { blobId: string; uid: string; title: string; startLocal: string; timeZone: string | null; duration: string; allDay: boolean; location: string; organizer: string; method: string; myStatus: string | null; error: string | null };
export type Participant = { id: string; name: string; email: string; role: "owner" | "attendee" | string; status: string };
export type EventAlert = { id: string; offsetSeconds: number; absolute: string | null };
export type Pending = { id: number; to: string; subject: string; error: string | null; kind?: "email" | "kontak" | "acara" | string; /** Waktu kirim (UTC) email terjadwal. */ sendAt?: string | null; /** Terisi di kotak masuk gabungan. */ account?: string };
export type View = { mailbox: string | null; starred?: boolean; label?: string; /** Kotak masuk semua akun. */ unified?: boolean; /** Email yang sedang ditunda. */ snoozed?: boolean };
/** `returned`: waktunya sudah tiba dan emailnya kembali ke Kotak Masuk. */
export type Snoozed = { id: string; until: string; returned: boolean };
/** Keadaan sebelum tunda diubah, untuk Urungkan. */
export type SnoozeBefore = { id: string; until: string | null; returned: boolean };
export type Snapshot = { folders: Folder[]; emails: Email[]; outbox: Pending[]; addresses: string[]; /** Email Kotak Masuk yang sedang ditunda; tidak ikut di `emails`. */ waiting?: Email[]; snoozed?: Snoozed[] };
export type Upload = { name: string; mime: string; data: string; blobId?: string; cid?: string };
export type Labeled = { value: string; label?: string | null };
export type Contact = { id: string; uid?: string; name: string; emails: Labeled[]; phones: Labeled[]; organization: string; kind?: "individual" | "group" | string; members?: string[]; /** Dari buku alamat yang hanya bisa dibaca. */ readOnly?: boolean };
export type ContactInput = { id?: string | null; name: string; emails: Labeled[]; phones: Labeled[]; organization: string; kind?: "individual" | "group"; members?: string[] };
export type ImportResult = { created: number; skipped: number };
export type Calendar = { id: string; name: string; color: string | null; canWrite: boolean };
export type Occurrence = { eventId: string; calendarId: string; title: string; startUtc: string; endUtc: string; allDay: boolean; color: string | null; recurring: boolean; localStart: string; /** Tempat khusus kejadian ini; kosong berarti sama dengan serinya. */ location?: string | null };
/** Aturan pengulangan; `nth` dengan beberapa `byDay` berarti posisi dalam himpunan (-1 = terakhir). */
export type RepeatRule = { frequency: string; interval?: number; count?: number | null; until?: string | null; byDay?: string[]; nth?: number | null };
/** `recurrence` pada acara lama: keep = jangan sentuh aturan, adjust = kirim `rules` tetapi pengecualian tetap, replace = ganti semuanya. */
export type EventInput = { id?: string | null; calendarId: string; title: string; description: string; location: string; start: string; timeZone: string | null; duration: string; allDay: boolean; repeat: string; repeatCount: number | null; attendees?: string[]; alertMinutes?: number | null; recurrence?: "keep" | "adjust" | "replace"; rules?: RepeatRule[]; excluded?: string[]; overrides?: Record<string, unknown>; descriptionChanged?: boolean; titleChanged?: boolean; calendarChanged?: boolean; wholeSeries?: boolean; locationChanged?: boolean; timeChanged?: boolean; descriptionLoaded?: boolean; timeZoneChanged?: boolean; alertChanged?: boolean; attendeesBefore?: { email: string; optional: boolean }[] };
export type CalendarEvent = { id: string; uid?: string; calendarId: string; title: string; description: string; location: string; start: string; timeZone: string | null; duration: string; allDay: boolean; rules: unknown[]; rulesPartial?: boolean; seriesPart?: boolean; descriptionLoaded?: boolean | null; attendeesLoaded?: boolean | null; excluded: string[]; overrides: unknown; participants?: Participant[]; organizerEmail?: string; alerts?: EventAlert[] };
export type Vacation = { enabled: boolean; fromDate: string | null; toDate: string | null; subject: string; textBody: string };
export type Capabilities = { contacts: boolean; calendars: boolean; vacation: boolean; /** Server memberi tahu pemakaian penyimpanan. */ quota?: boolean; /** Tugas dan catatan tidak disimpan di server (POP3). */ pimLocal?: boolean; /** Tidak ada kalender yang boleh ditulis (akun IMAP). */ calendarReadOnly?: boolean; /** Akun IMAP: true bila server mengabari peserta tiap acara berubah, false bila tidak mengirim undangan. Kosong untuk jenis akun lain. */ calendarInvites?: boolean | null; /** Tidak ada buku alamat yang boleh ditulis (akun IMAP). */ contactsReadOnly?: boolean };
/** Kalender dan kontak akun IMAP. `ask`: alamat di host lain yang menunggu izin. */
export type DavStatus = { calendar: string | null; contacts: string | null; url: string | null; username: string | null; ask: string | null; refused: boolean };
export type RuleCondition =
  | { field: "from" | "to" | "subject"; op: "contains" | "is" | "startsWith" | "endsWith"; value: string }
  | { field: "hasAttachment" }
  | { field: "sizeOver"; value: string };
export type RuleAction =
  | { kind: "moveTo"; folder: string }
  | { kind: "markRead" }
  | { kind: "flag" }
  | { kind: "label"; slug: string }
  | { kind: "discard" };
export type Rule = { id: string; name: string; enabled: boolean; matchAll: boolean; conditions: RuleCondition[]; actions: RuleAction[]; stop: boolean };
export type SieveState = { rules: Rule[]; editable: boolean; otherActive: string | null; raw: string | null; /** Dijalankan Lettra di komputer ini, bukan oleh server. */ local?: boolean };
export type PstFolder = { id: string; name: string; depth: number; count: number; mail: boolean; kind?: "mail" | "contacts" | "calendar" | "tasks" | "notes" | "other" };
/** Tujuan impor: folder baru otomatis, folder baru bernama, atau folder yang sudah ada. */
export type PstDestination = { target?: string | null; newName?: string | null };
export type PstProgress = { done: number; total: number; folder: string };
export type PstResult = { imported: number; failed: number; skipped: number; cancelled: boolean; error: string | null; folder?: string | null; duplicates?: number; contacts?: number; events?: number; tasks?: number; notes?: number };
export type QuotaInfo = { used: number; limit: number | null; name: string };
export type DraftPayload = { id: string | null; to: string; cc: string; bcc: string; subject: string; html: string; text: string; attachments: Upload[] };
export type MailtoDraft = { to: string; cc: string; bcc: string; subject: string; body: string };
export type HeaderLine = { name: string; value: string };
export type EmailSource = { headers: HeaderLine[]; text: string; truncated: boolean };
export type SaveAll = { folder: string; count: number };
export type Preview = { kind: "image" | "text" | "none"; data: string };
export type LabelDef = { id: string; name: string; color: string };
/** Nama aturan yang memakai satu label. `off`: dimatikan karena tidak punya tindakan lain. `foreign`: dipakai skrip yang tidak bisa disunting Lettra. */
export type LabelUse = { rules: string[]; off: string[]; foreign: boolean };
/** Kotak masuk satu akun di dalam kotak masuk gabungan. */
export type UnifiedPart = { account: string; folders: Folder[]; labels: LabelDef[]; emails: Email[]; outbox: Pending[]; waiting?: Email[]; snoozed?: Snoozed[] };
export type SavedSearch = { id: string; name: string; query: string };
export type SearchFilter = { text: string; from?: string; to?: string; subject?: string; hasAttachment?: boolean; unread?: boolean; flagged?: boolean; before?: string; after?: string; folder?: string; label?: string; minSizeKb?: number };
export type Identity = { id: string; name: string; email: string; textSignature: string };
export type Outgoing = { to: string; cc: string; bcc: string; subject: string; html: string; text: string; inReplyTo: string | null; attachments: Upload[]; identityId?: string | null; holdSeconds?: number; /** Kirim terjadwal: waktu mutlak (ISO, UTC), menggantikan `holdSeconds`. */ sendAt?: string | null; requestReceipt?: boolean; priority?: string; replyTo?: string; protect?: Protect | null };
export type Status = { offline: boolean; needLogin: boolean; message: string | null };
export type Action = "flag" | "seen" | "move" | "destroy";
/** `problem`: akun lain yang gagal dibuka saat Lettra dimulai. */
export type AccountInfo = { email: string; server: string; problem?: string };
export type AccountSummary = { email: string; server: string; unread: number; current: boolean };

/** "quiet": diizinkan, tetapi banner dimatikan. */
export type NotificationPermission = "unasked" | "denied" | "quiet" | "allowed";

export interface Backend extends TasksApi, NotesApi {
  account: string;
  server?: string;
  live: boolean;
  labels: Label[];
  snapshot(view: View, limit?: number): Promise<Snapshot>;
  subscribe(onChange: () => void, onStatus: (s: Status) => void): () => void;
  open(id: string, allowRemote: boolean): Promise<Opened>;
  action(kind: Action, id: string, value?: boolean, mailbox?: string): Promise<void>;
  /** Masuk Kotak Keluar dan ditahan selama `holdSeconds`. Mengembalikan id di Kotak Keluar. */
  send(message: Outgoing): Promise<number>;
  outbox(id: number, retry: boolean): Promise<void>;
  /** Kirim email terjadwal tanpa menunggu waktunya. */
  sendNow(id: number): Promise<void>;
  loadOlder(mailbox: string): Promise<number>;
  thread(threadId: string): Promise<Email[]>;
  saveDraft(draft: DraftPayload): Promise<string>;
  discardDraft(id: string): Promise<void>;
  capabilities(): Promise<Capabilities>;
  /** null: bukan akun IMAP. */
  davStatus(): Promise<DavStatus | null>;
  /** `password` null: password tersimpan tetap dipakai. */
  davConfigure(url: string, username: string, password: string | null): Promise<DavStatus>;
  davAllow(url: string): Promise<DavStatus>;
  contacts(query?: string, kind?: "individual" | "group"): Promise<Contact[]>;
  importVcf(dataBase64: string): Promise<ImportResult>;
  /** Teks vCard untuk semua orang (atau id tertentu). Grup dilewati. */
  exportVcf(): Promise<string>;
  duplicates(): Promise<Contact[][]>;
  mergeContacts(primaryId: string, otherIds: string[]): Promise<Contact>;
  saveContact(input: ContactInput): Promise<Contact>;
  deleteContact(id: string): Promise<void>;
  calendars(): Promise<Calendar[]>;
  calendarRange(from: string, to: string): Promise<Occurrence[]>;
  getEvent(id: string): Promise<CalendarEvent>;
  saveEvent(input: EventInput): Promise<CalendarEvent>;
  /** `notify`: kirim pembatalan ke peserta. */
  /** `series`: Exchange saja, hapus seluruh seri dari kejadian ini. */
  deleteEvent(id: string, notify: boolean, series?: boolean): Promise<void>;
  /** Jawab undangan di email: accepted, tentative, declined. */
  invitationRespond(blobId: string, status: string): Promise<CalendarEvent>;
  /** Impor isi berkas .ics (base64). Mengembalikan jumlah acara yang dibuat. */
  importIcs(dataBase64: string): Promise<number>;
  /** Pilih berkas .pst; null kalau dibatalkan. */
  pstPick(): Promise<string | null>;
  pstScan(path: string): Promise<PstFolder[]>;
  pstImport(path: string, folders: string[], dest: PstDestination, onProgress: (p: PstProgress) => void): Promise<PstResult>;
  pstCancel(): Promise<void>;
  vacation(): Promise<Vacation>;
  setVacation(value: Vacation): Promise<void>;
  createFolder(name: string): Promise<string>;
  renameFolder(id: string, name: string): Promise<void>;
  deleteFolder(id: string): Promise<void>;
  actionBulk(kind: Action, ids: string[], value?: boolean, mailbox?: string): Promise<void>;
  markFolderRead(mailbox: string): Promise<number>;
  emptyFolder(mailbox: string): Promise<number>;
  identities(): Promise<Identity[]>;
  identityUpdate(id: string, name: string, textSignature: string): Promise<Identity>;
  /** Hentikan email di Kotak Keluar dan ambil isinya. Barisnya tetap ada sampai dibuang lewat `outbox`. */
  undoSend(id: number): Promise<Outgoing>;
  sendReceipt(emailId: string): Promise<void>;
  labelList(): Promise<LabelDef[]>;
  labelSave(name: string, color: string): Promise<LabelDef>;
  labelRename(slug: string, name: string, color: string | null): Promise<LabelDef>;
  /** Aturan yang memakai label ini; ditanyakan sebelum menghapusnya. */
  labelUses(slug: string): Promise<LabelUse>;
  labelDelete(slug: string): Promise<LabelUse>;
  labelApply(ids: string[], slug: string, value: boolean): Promise<void>;
  /** Tunda sampai `until` (UTC), atau kembalikan sekarang bila `null`. Seluruh percakapannya di Kotak Masuk ikut. */
  snooze(ids: string[], until: string | null): Promise<SnoozeBefore[]>;
  snoozeUndo(before: SnoozeBefore[]): Promise<void>;
  searchAdvanced(filter: SearchFilter): Promise<Email[]>;
  /** Akun IMAP dan Exchange: lanjutan di server. null bila hasil searchAdvanced sudah lengkap. */
  searchServer?(filter: SearchFilter): Promise<Email[] | null>;
  savedSearches(): Promise<SavedSearch[]>;
  saveSearch(name: string, query: string): Promise<SavedSearch>;
  deleteSearch(id: string): Promise<void>;
  unsubscribe(url: string, oneClick: boolean): Promise<void>;
  saveEml(emailId: string): Promise<string>;
  emailSource(emailId: string): Promise<EmailSource>;
  saveAllAttachments(emailId: string): Promise<SaveAll>;
  attachmentPreview(emailId: string, blobId: string): Promise<Preview>;
  trustedSenders(): Promise<string[]>;
  trustSender(email: string, trusted: boolean): Promise<string[]>;
  autostartGet(): Promise<boolean>;
  autostartSet(enabled: boolean): Promise<void>;
  sieveGet(): Promise<SieveState>;
  sieveSave(rules: Rule[], replaceActive: boolean): Promise<void>;
  sieveBlockSender(email: string): Promise<void>;
  quota(): Promise<QuotaInfo[]>;
  subscribeDesktop(handlers: { onMailto: (d: MailtoDraft) => void; onNew: () => void; onOpenEmail: (target: { account: string; id: string; mailboxId: string }) => void; onOpenTask?: (target: { account: string; uid: string }) => void }): () => void;
  /** Email asal tugas menurut Message-ID: cache dulu, lalu server. */
  openByMessageId(messageId: string): Promise<Email>;
  saveAttachment(emailId: string, blobId: string): Promise<string>;
  openLink(url: string): Promise<void>;
  settings(): Promise<Record<string, string>>;
  setSetting(key: string, value: string): Promise<void>;
  sync(): Promise<void>;
  /** Keluarkan akun yang sedang dipilih; mengembalikan akun berikutnya bila masih ada. */
  logout(): Promise<AccountInfo | null>;
  accounts(): Promise<AccountSummary[]>;
  /** Kotak masuk semua akun, satu bagian per akun. */
  unified?(limit?: number): Promise<UnifiedPart[]>;
  /** Backend untuk akun lain tanpa mengganti akun yang dipilih. */
  forAccount?(email: string): Backend;
  switchAccount(email: string): Promise<AccountInfo>;
  addAccount(email: string, server?: string): Promise<AccountInfo>;
  /** Akun IMAP: sinkron folder yang baru dibuka. */
  folderOpened?(mailbox: string): Promise<void>;
  /** Akun IMAP/POP3: simpan password baru setelah dites. */
  mailPassword?(password: string): Promise<void>;
  /** Email yang belum terkirim di akun ini; ikut terhapus saat keluar. */
  unsent(email: string): Promise<{ total: number; scheduled: number }>;
  removeAccount(email: string): Promise<AccountInfo | null>;
  /** Jumlah belum dibaca akun lain berubah. */
  subscribeAccounts(onChange: () => void): () => void;
  version(): Promise<string>;
  openNotificationSettings(): Promise<void>;
  /** Izin notifikasi dari macOS; null bila tidak bisa diketahui. `ask` menampilkan pertanyaan izin kalau belum pernah dijawab. */
  notificationPermission(ask: boolean): Promise<NotificationPermission | null>;
  cryptKeys?(): Promise<EmailKey[]>;
  cryptGenerate?(name: string, email: string, postQuantum: boolean): Promise<EmailKey>;
  cryptImport?(dataBase64: string, password: string): Promise<EmailKey[]>;
  cryptDelete?(id: string): Promise<void>;
  /** Simpan ke Unduhan: bagian publik, atau cadangan lengkap kalau `password` diisi. */
  cryptExport?(id: string, password: string | null): Promise<string>;
  cryptSaveSender?(emailId: string, id: string): Promise<EmailKey>;
  cryptCheck?(identityId: string | null, to: string): Promise<CryptChoice[]>;
  /** Hanya jalan kalau setelan `keyLookup` menyala. Tidak menyimpan apa pun. */
  cryptLookup?(emails: string[]): Promise<KeyFound[]>;
  cryptLookupSave?(email: string, id: string): Promise<EmailKey>;
}

export function liveBackend(account: string, server?: string): Backend {
  return {
    account,
    server,
    live: true,
    labels: [],
    snapshot: (v, limit) => invoke("snapshot", { mailbox: v.mailbox, starred: !!v.starred, label: v.label ?? null, limit: limit ?? null }),
    subscribe(onChange, onStatus) {
      const offs = [listen("changed", onChange), listen<Status>("status", (e) => onStatus({ ...e.payload, message: e.payload.message ? translateRust(e.payload.message) : null }))];
      return () => offs.forEach((p) => p.then((off) => off()));
    },
    open: (id, allowRemote) => invoke<Opened>("open_email", { account, id, allowRemote })
      .then((o) => (o.protection?.problem ? { ...o, protection: { ...o.protection, problem: translateRust(o.protection.problem) } } : o)),
    cryptKeys: () => invoke("crypt_keys"),
    cryptGenerate: (name, email, postQuantum) => invoke("crypt_generate", { name, email, postQuantum }),
    cryptImport: (dataBase64, password) => invoke("crypt_import", { dataBase64, password }),
    cryptDelete: (id) => invoke("crypt_delete", { id }),
    cryptExport: (id, password) => invoke("crypt_export", { id, password }),
    cryptSaveSender: (emailId, id) => invoke("crypt_save_sender", { account, emailId, id }),
    cryptCheck: (identityId, to) => invoke("crypt_check", { account, identityId, to }),
    cryptLookup: (emails) => invoke("crypt_lookup", { account, emails }),
    cryptLookupSave: (email, id) => invoke("crypt_lookup_save", { email, id }),
    action: (kind, id, value, mailbox) => invoke("action", { account, kind, id, value, mailbox }),
    send: (message) => invoke("send_email", { account, message }),
    outbox: (id, retry) => invoke("outbox_action", { account, id, retry }),
    sendNow: (id) => invoke("outbox_send_now", { account, id }),
    loadOlder: (mailbox) => invoke("load_older", { account, mailbox }),
    thread: (threadId) => invoke("thread_emails", { account, threadId }),
    saveDraft: (draft) => invoke("save_draft", { account, draft }),
    discardDraft: (id) => invoke("discard_draft", { account, id }),
    capabilities: () => invoke("capabilities"),
    davStatus: () => invoke("dav_status"),
    davConfigure: (url, username, password) => invoke("dav_configure", { url, username, password }),
    davAllow: (url) => invoke("dav_allow", { url }),
    contacts: (query, kind) => invoke("contacts_list", { query: query ?? null, kind: kind ?? null }),
    importVcf: (dataBase64) => invoke("contacts_import_vcf", { dataBase64 }),
    exportVcf: () => invoke("contacts_export_vcf"),
    duplicates: () => invoke("contacts_duplicates"),
    mergeContacts: (primaryId, otherIds) => invoke("contacts_merge", { primaryId, otherIds }),
    saveContact: (input) => invoke("contact_save", { input }),
    deleteContact: (id) => invoke("contact_delete", { id }),
    tasks: () => invoke("tasks_list", { account }),
    saveTask: (input) => invoke("task_save", { account, input }),
    deleteTask: (uid) => invoke("task_delete", { account, uid }),
    toggleTask: (uid, done) => invoke("task_toggle", { account, uid, done }),
    renameTaskList: (from, to) => invoke("task_lists_rename", { account, from, to }),
    notes: () => invoke("notes_list", { account }),
    note: (uid) => invoke("note_get", { account, uid }),
    saveNote: (input) => invoke("note_save", { account, input }),
    deleteNote: (uid) => invoke("note_delete", { account, uid }),
    renameNoteLabel: (from, to) => invoke("note_labels_rename", { account, from, to }),
    calendars: () => invoke("calendars_list"),
    calendarRange: (from, to) => invoke("calendar_range", { from, to }),
    getEvent: (id) => invoke("event_get", { id }),
    saveEvent: (input) => invoke("event_save", { input }),
    deleteEvent: (id, notify, series) => invoke("event_delete", { id, notify, series: series ?? false }),
    invitationRespond: (blobId, status) => invoke("invitation_respond", { account, blobId, status }),
    importIcs: (dataBase64) => invoke("import_ics_data", { dataBase64 }),
    pstPick: () => invoke("pst_pick"),
    pstScan: (path) => invoke("pst_scan", { path }),
    pstImport: async (path, folders, dest, onProgress) => {
      const off = await listen<PstProgress>("pst-progress", (e) => onProgress(e.payload));
      try {
        return await invoke<PstResult>("pst_import", { path, folders, target: dest.target ?? null, newName: dest.newName ?? null, prefix: t("Impor") });
      } finally {
        off();
      }
    },
    pstCancel: () => invoke("pst_cancel"),
    vacation: () => invoke("vacation_get"),
    setVacation: (vacation) => invoke("vacation_set", { vacation }),
    createFolder: (name) => invoke("folder_create", { name }),
    renameFolder: (id, name) => invoke("folder_rename", { id, name }),
    deleteFolder: (id) => invoke("folder_delete", { id }),
    async actionBulk(kind, ids, value, mailbox) {
      // Rust menerima paling banyak 500 email sekali aksi (bulk::MAX_IDS).
      for (let i = 0; i === 0 || i < ids.length; i += 500) {
        await invoke("action_bulk", { account, kind, ids: ids.slice(i, i + 500), value: value ?? null, mailbox: mailbox ?? null });
      }
    },
    markFolderRead: (mailbox) => invoke("mark_folder_read", { account, mailbox }),
    emptyFolder: (mailbox) => invoke("empty_folder", { mailbox }),
    identities: () => invoke("identities", { account }),
    identityUpdate: (id, name, textSignature) => invoke("identity_update", { id, name, textSignature }),
    undoSend: (id) => invoke("undo_send", { account, id }),
    sendReceipt: (emailId) => invoke("send_receipt", { account, emailId }),
    labelList: () => invoke("labels", { account }),
    labelSave: (name, color) => invoke("label_save", { account, name, color }),
    labelRename: (slug, name, color) => invoke("label_rename", { slug, name, color }),
    labelUses: (slug) => invoke("label_uses", { slug }),
    labelDelete: (slug) => invoke("label_delete", { slug }),
    snooze: (ids, until) => invoke("snooze", { account, ids, until }),
    snoozeUndo: (before) => invoke("snooze_undo", { account, before }),
    labelApply: (ids, slug, value) => invoke("label_apply", { account, ids, slug, value }),
    searchAdvanced: (filter) => invoke("search_advanced", { account, filter }),
    searchServer: (filter) => invoke("search_server", { account, filter }),
    savedSearches: () => invoke("saved_searches"),
    saveSearch: (name, query) => invoke("saved_search_save", { name, query }),
    deleteSearch: (id) => invoke("saved_search_delete", { id }),
    unsubscribe: (url, oneClick) => invoke("unsubscribe", { url, oneClick }),
    saveEml: (emailId) => invoke("save_eml", { account, emailId }),
    emailSource: (emailId) => invoke("email_source", { account, emailId }),
    saveAllAttachments: (emailId) => invoke("save_all_attachments", { account, emailId }),
    attachmentPreview: (emailId, blobId) => invoke("attachment_preview", { account, emailId, blobId }),
    trustedSenders: () => invoke("trusted_senders", { account }),
    trustSender: (email, trusted) => invoke("trust_sender", { account, email, trusted }),
    autostartGet: () => invoke("autostart_get"),
    autostartSet: (enabled) => invoke("autostart_set", { enabled }),
    sieveGet: () => invoke("sieve_get"),
    sieveSave: (rules, replaceActive) => invoke("sieve_save", { rules, replaceActive }),
    sieveBlockSender: (email) => invoke("sieve_block_sender", { account, email }),
    quota: () => invoke("quota"),
    openByMessageId: (messageId) => invoke("email_open_by_message_id", { account, messageId }),
    subscribeDesktop({ onMailto, onNew, onOpenEmail, onOpenTask }) {
      // Draft mailto diambil dari antrean Rust, termasuk yang datang sebelum UI siap.
      const ambil = () => {
        invoke<MailtoDraft[]>("take_pending_mailto")
          .then((list) => list.forEach((draft) => onMailto(draft)))
          .catch(() => {});
      };
      const offs = [
        listen("mailto-pending", ambil),
        listen("compose-new", () => onNew()),
        listen<{ account: string; id: string; mailboxId: string }>("open-email", (e) => onOpenEmail(e.payload)),
        listen<{ account: string; uid: string }>("open-task", (e) => onOpenTask?.(e.payload)),
      ];
      ambil();
      return () => offs.forEach((p) => p.then((off) => off()));
    },
    saveAttachment: (emailId, blobId) => invoke("save_attachment", { account, emailId, blobId }),
    openLink: (url) => invoke("open_link", { url }),
    settings: () => invoke("settings", { account }),
    setSetting: (key, value) => invoke("set_setting", { account, key, value }),
    sync: () => invoke("sync_now", { account }),
    folderOpened: (mailbox) => invoke("folder_opened", { mailbox }),
    mailPassword: (password) => invoke("mail_password", { password }),
    logout: () => invoke("logout"),
    accounts: () => invoke("accounts_list"),
    unified: (limit) => invoke("unified_inbox", { limit: limit ?? null }),
    forAccount: (email) => liveBackend(email),
    switchAccount: (email) => invoke("account_switch", { email }),
    addAccount: (email, server) => invoke("account_add", { email, server: server || null }),
    unsent: (email) => invoke("outbox_unsent", { account: email }),
    removeAccount: (email) => invoke("account_remove", { email }),
    subscribeAccounts(onChange) {
      const off = listen("accounts-changed", onChange);
      return () => { off.then((f) => f()); };
    },
    version: () => invoke("app_version"),
    openNotificationSettings: () => invoke("open_notification_settings"),
    notificationPermission: (ask) => invoke("notification_permission", { ask }),
  };
}

/** Akun contoh, dipakai bersama oleh semua objek demo supaya pemilih akun bisa dicoba. */
const DEMO_ACCOUNTS: AccountSummary[] = [
  { email: "uji@lettra.test", server: "Mode contoh", unread: 3, current: true },
  { email: "kerja@contoh.test", server: "Mode contoh", unread: 1, current: false },
];
let demoAccounts = DEMO_ACCOUNTS;

function demoInfo(a: AccountSummary): AccountInfo {
  return { email: a.email, server: a.server };
}

function demoRemove(current: string, email: string): AccountInfo | null {
  demoAccounts = demoAccounts.filter((a) => a.email !== email);
  if (email !== current) return { email: current, server: "Mode contoh" };
  return demoAccounts[0] ? demoInfo(demoAccounts[0]) : null;
}

/** Perkiraan ukuran email contoh: isi HTML ditambah lampiran ("240 KB"). */
function demoSize(m: { html: string; attachments: { size: string }[] }): number {
  const kb = m.attachments.reduce((n, a) => n + (parseFloat(a.size) || 0) * (/MB/i.test(a.size) ? 1024 : 1), 0);
  return m.html.length + Math.round(kb * 1024);
}

/** Data contoh di memori, dipakai untuk melihat tampilan di browser. */
export function demoBackend(account = "uji@lettra.test"): Backend {
  // Semua akun contoh sudah dikeluarkan, lalu mode contoh dibuka lagi: mulai dari awal.
  if (demoAccounts.length === 0) demoAccounts = DEMO_ACCOUNTS;
  const samples = account === "kerja@contoh.test" ? workMessages : sampleMessages;
  const others = new Map<string, Backend>();
  const other = (email: string) => {
    let b = others.get(email);
    if (!b) { b = demoBackend(email); b.subscribe(() => changed(), () => {}); others.set(email, b); }
    return b;
  };
  /** Contoh email bertanda tangan (m1) dan terenkripsi (m5). */
  const demoProtected = (id: string) => samples === sampleMessages && (id === "m1" || id === "m5");
  let emails: Email[] = samples.map((m) => ({
    id: m.id, threadId: m.subject.replace(/^Re: /, ""), fromName: m.from.name, fromEmail: m.from.email, to: m.to, cc: "", replyTo: "",
    subject: m.subject, preview: m.id === "m5" && demoProtected(m.id) ? "" : m.preview, encrypted: m.id === "m5" && demoProtected(m.id), receivedAt: m.date, unread: m.unread, flagged: m.flagged,
    hasAttachment: m.attachments.length > 0 && !(m.id === "m5" && demoProtected(m.id)), size: demoSize(m), mailboxIds: [m.folderId], labels: m.labels,
  }));
  const listeners = new Set<() => void>();
  const changed = () => listeners.forEach((f) => f());
  const english = getLang() === "en";
  const pim = { ...demoTasks(() => changed(), english), ...demoNotes(() => changed(), english) };
  const settings: Record<string, string> = {};
  let contacts: Contact[] = [
    { id: "k1", name: "Budi Santoso", emails: [{ value: "budi@contoh.test", label: "work" }], phones: [{ value: "+62 812 0000 0001" }], organization: "PT Contoh" },
    { id: "k2", name: "Sari Wijaya", emails: [{ value: "sari@contoh.test", label: "work" }], phones: [], organization: "PT Contoh" },
    { id: "k3", name: "Rina Kartika", emails: [{ value: "rina@contoh.test" }], phones: [{ value: "+62 811 0000 0003", label: "private" }], organization: "" },
    { id: "k4", name: "Tim IT", emails: [{ value: "it@contoh.test", label: "work" }], phones: [], organization: "Kantor" },
    { id: "k5", name: "Andi Pratama", emails: [{ value: "andi@contoh.test" }], phones: [], organization: "PT Lain" },
    { id: "k6", name: "Budi S.", emails: [{ value: "BUDI@contoh.test" }, { value: "budi.pribadi@contoh.test", label: "private" }], phones: [], organization: "" },
    { id: "g1", name: "Tim Proyek", emails: [], phones: [], organization: "", kind: "group", members: ["uid-k1", "uid-k2", "uid-k4"] },
  ].map((c) => ({ kind: "individual", uid: `uid-${c.id}`, ...c }));

  let demoFolders: Folder[] = sampleFolders.map((f) => ({ ...f, total: 0 }));
  let demoLabels: LabelDef[] = [
    { id: "proyek", name: "Proyek", color: "#4f6bed" },
    { id: "penting", name: "Penting", color: "#d1435b" },
  ];
  const checkDemoLabel = (name: string, slug?: string) => {
    if (demoLabels.some((l) => l.id !== slug && l.name.toLowerCase() === name.trim().toLowerCase())) throw t("Label ini sudah ada");
  };
  let demoSaved: SavedSearch[] = [];
  const demoKey = (name: string, email: string, mine: boolean, seed: string): EmailKey => ({ id: seed.repeat(10).slice(0, 40), kind: "pgp", name, emails: [email], created: "2026-11-02T03:00:00Z", expires: null, issuer: "", mine, revoked: false, expired: false, canEncrypt: true, canSign: true });
  let demoKeys: EmailKey[] = [demoKey("Uji Lettra", account, true, "7A3F09C1"), demoKey("Budi Santoso", "budi@contoh.test", false, "E51B8D20")];
  let demoRules: Rule[] = [
    { id: "r1", name: "Dari bos", enabled: true, matchAll: true, conditions: [{ field: "from", op: "contains", value: "bos@contoh.test" }], actions: [{ kind: "flag" }], stop: false },
  ];
  let demoIdentities: Identity[] = [
    { id: "id1", name: "Uji Lettra", email: "uji@lettra.test", textSignature: "Salam" },
    { id: "id2", name: "Tim IT", email: "it@lettra.test", textSignature: "" },
  ];
  let demoVacation: Vacation = { enabled: false, fromDate: null, toDate: null, subject: "", textBody: "" };
  const demoCalendars: Calendar[] = [
    { id: "cal1", name: "Pribadi", color: "#4f6bed", canWrite: true },
  ];
  /** Tanggal lokal `n` hari dari hari ini, supaya kalender contoh tidak pernah basi. */
  const demoDay = (n: number) => { const d = new Date(); d.setDate(d.getDate() + n); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`; };
  const demoTuesday = ((2 - new Date().getDay() + 7) % 7) - 21;
  // Acara contoh: satu berulang mingguan, supaya demo browser tidak kosong.
  let demoEvents: CalendarEvent[] = [
    { id: "ev1", calendarId: "cal1", title: "Rapat mingguan", description: "Bahas rilis versi 2.\n\nAgenda:\n1. Hasil uji\n2. Catatan rilis\n\nBahan: https://contoh.test/rapat", location: "Ruang 2", start: `${demoDay(demoTuesday)}T09:00:00`, timeZone: "Asia/Jakarta", duration: "PT1H", allDay: false, rules: [{ frequency: "weekly", count: 10 }], excluded: [], overrides: null },
    { id: "ev2", calendarId: "cal1", title: "Makan siang", description: "", location: "", start: `${demoDay(1)}T12:00:00`, timeZone: "Asia/Jakarta", duration: "PT1H", allDay: false, rules: [], excluded: [], overrides: null },
    { id: "ev3", calendarId: "cal1", title: "Cuti bersama", description: "", location: "", start: `${demoDay(3)}T00:00:00`, timeZone: "Asia/Jakarta", duration: "P1D", allDay: true, rules: [], excluded: [], overrides: null },
    { id: "ev4", calendarId: "cal1", title: "Review bulanan", description: "", location: "", start: `${demoDay(6)}T14:00:00`, timeZone: "Asia/Jakarta", duration: "PT90M", allDay: false, rules: [], excluded: [], overrides: null },
  ];

  const menitDemo = (duration: string) => {
    const hari = /P(\d+)D/.exec(duration);
    return (duration.match(/(\d+)([HM])/g) ?? []).reduce((total, part) => total + Number(part.slice(0, -1)) * (part.endsWith("H") ? 60 : 1), 0) + (hari ? Number(hari[1]) * 1440 : 0);
  };
  const lokalDemo = (d: Date) => new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 19);
  const demoOverrides = (ev?: CalendarEvent) => (ev?.overrides ?? {}) as Record<string, Partial<CalendarEvent>>;
  /** Satu kejadian: `idSeri#waktuAsli`. */
  const demoPart = (id: string): CalendarEvent | undefined => {
    const [seri, kunci] = id.split("#");
    const ev = demoEvents.find((e) => e.id === seri);
    if (!ev || !kunci) return ev;
    return ev.excluded.includes(kunci) ? undefined : { ...ev, start: kunci, ...demoOverrides(ev)[kunci], id, rules: [], excluded: [], overrides: null, seriesPart: true };
  };

  const expandDemo = (from: string, to: string): Occurrence[] => {
    const mulai = new Date(from).getTime();
    const selesai = new Date(to).getTime();
    const out: Occurrence[] = [];
    for (const ev of demoEvents) {
      const durasiMenit = menitDemo(ev.duration);
      const [aturan] = ev.rules as { frequency?: string; count?: number | null }[];
      const langkah = { daily: 1, weekly: 7 }[aturan?.frequency ?? ""] ?? 0;
      const batas = langkah ? aturan.count ?? 400 : 1;
      for (let i = 0; i < batas; i += 1) {
        // Jam contoh dianggap jam komputer ini, jadi "makan siang" selalu tampil jam 12.
        const waktu = new Date(ev.start);
        waktu.setDate(waktu.getDate() + i * langkah);
        const kunci = lokalDemo(waktu);
        if (waktu.getTime() > selesai) break;
        if (waktu.getTime() + durasiMenit * 60000 < mulai || ev.excluded.includes(kunci)) continue;
        out.push({
          eventId: ev.id, calendarId: ev.calendarId, title: ev.title, startUtc: waktu.toISOString(), endUtc: new Date(waktu.getTime() + durasiMenit * 60000).toISOString(),
          allDay: ev.allDay, color: demoCalendars[0].color, recurring: langkah > 0, localStart: kunci,
        });
      }
    }
    // Kejadian yang diubah sendiri tampil dengan perubahannya.
    for (const o of out) {
      const part = demoOverrides(demoEvents.find((e) => e.id === o.eventId))[o.localStart];
      if (!part?.start || !part.duration) continue;
      const mulai = new Date(part.start).getTime();
      Object.assign(o, { title: part.title, location: part.location, allDay: part.allDay, startUtc: new Date(mulai).toISOString(), endUtc: new Date(mulai + menitDemo(part.duration) * 60000).toISOString() });
    }
    return out.sort((a, b) => a.startUtc.localeCompare(b.startUtc));
  };

  const demoInvitation = (blobId: string): InvitationInfo => {
    const uid = "rapat-proyek@contoh.test";
    const ev = demoEvents.find((e) => e.uid === uid);
    const me = ev?.participants?.find((p) => p.id === "me");
    return {
      blobId, uid, title: "Rapat proyek Lettra", startLocal: "2026-12-10T09:00:00", timeZone: "Asia/Jakarta", duration: "PT1H", allDay: false,
      location: "Ruang 3", organizer: "budi@contoh.test", method: "request", myStatus: me?.status ?? "needs-action",
      error: null,
    };
  };

  const searchContacts = (query?: string) => {
    const q = (query ?? "").trim().toLowerCase();
    const list = [...contacts].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
    if (!q) return list;
    return list.filter((c) => [c.name, c.organization, ...c.emails.map((e) => e.value), ...c.phones.map((p) => p.value)]
      .some((v) => v.toLowerCase().includes(q)));
  };
  const find = (id: string) => samples.find((m) => m.id === id);
  // Message-ID contoh; email pertama dipakai tugas contoh "Kirim revisi penawaran".
  const NOT_SENT = "Mode contoh: email tidak dikirim.";
  let outbox: { id: number; message: Outgoing; until: number; stopped: boolean }[] = [];
  let snoozed: Snoozed[] = [];
  const setSnoozed = (ids: string[], next: SnoozeBefore[]) => {
    snoozed = [...snoozed.filter((s) => !ids.includes(s.id)), ...next.filter((s): s is Snoozed => !!s.until)];
    for (const s of snoozed.filter((x) => !x.returned)) {
      const wait = Date.parse(s.until) - Date.now();
      // Batas setTimeout sekitar 24 hari.
      if (wait < 2 ** 31) setTimeout(() => changed(), Math.max(wait, 0) + 1);
    }
    changed();
  };
  /** Yang waktunya sudah tiba kembali sebagai belum dibaca. */
  const wakeSnoozed = () => {
    const due = snoozed.filter((s) => !s.returned && Date.parse(s.until) <= Date.now()).map((s) => s.id);
    if (!due.length) return;
    snoozed = snoozed.map((s) => (due.includes(s.id) ? { ...s, returned: true } : s));
    emails = emails.map((m) => (due.includes(m.id) ? { ...m, unread: true } : m));
  };
  const demoMessageId = (id: string) => (id === "m1" ? "penawaran-0412@contoh.test" : `${id}@lettra.test`);
  return {
    account,
    live: false,
    labels: [],
    async snapshot(v, limit) {
      const mailbox = v.mailbox ?? "inbox";
      wakeSnoozed();
      const inInbox = (id: string) => emails.some((m) => m.id === id && m.mailboxIds.includes("inbox"));
      const waiting = snoozed.filter((s) => !s.returned && inInbox(s.id));
      const hidden = (m: Email, folder: string) => folder === "inbox" && waiting.some((s) => s.id === m.id);
      return {
        folders: demoFolders.map((f) => ({
          ...f,
          unread: emails.filter((m) => m.mailboxIds.includes(f.id) && m.unread && !hidden(m, f.id)).length,
          total: emails.filter((m) => m.mailboxIds.includes(f.id) && !hidden(m, f.id)).length,
        })),
        emails: emails
          .filter((m) => (v.starred ? m.flagged : v.label ? m.labels?.includes(v.label) || m.keywords?.includes(`$label-${v.label}`) : m.mailboxIds.includes(mailbox) && !hidden(m, mailbox)))
          .sort((a, b) => b.receivedAt.localeCompare(a.receivedAt))
          .slice(0, limit ?? 500),
        outbox: outbox.map((o) => ({ id: o.id, to: o.message.to, subject: o.message.subject, kind: "email", sendAt: o.message.sendAt, error: o.stopped ? "Pengiriman dibatalkan" : Date.now() < o.until ? null : t(NOT_SENT) })),
        addresses: [...new Set(emails.map((m) => m.fromEmail))],
        waiting: waiting.map((s) => emails.find((m) => m.id === s.id)!),
        snoozed: snoozed.filter((s) => inInbox(s.id)),
      };
    },
    // Kalender dan Kontak ikut mendengarkan; menutupnya tidak boleh membuat daftar email berhenti diperbarui.
    subscribe(onChange) { listeners.add(onChange); return () => { listeners.delete(onChange); }; },
    async open(id) {
      const m = find(id)!;
      return {
        html: m.html, text: m.html.replace(/<\/p>|<br\s*\/?>/gi, "\n").replace(/<[^>]+>/g, "").trim() || m.preview, hasRemote: false, messageId: demoMessageId(id),
        attachments: m.attachments.map((a) => ({ blobId: a.name, name: a.name, mime: "", size: parseInt(a.size, 10) * 1024 })),
        invitations: m.attachments.filter((a) => a.name.toLowerCase().endsWith(".ics")).map((a) => demoInvitation(a.name)),
        ...(demoProtected(id) ? { protection: { method: "pgp" as const, encrypted: id === "m5", opened: id === "m5", signature: "valid" as const, signer: `${m.from.name} <${m.from.email}>`, fingerprint: demoKeys.find((k) => !k.mine)?.id ?? "", problem: null, offer: null } } : {}),
      };
    },
    async action(kind, id, value, mailbox) {
      emails = kind === "destroy" ? emails.filter((m) => m.id !== id) : emails.map((m) => m.id !== id ? m
        : kind === "flag" ? { ...m, flagged: !!value } : kind === "seen" ? { ...m, unread: !value } : { ...m, mailboxIds: [mailbox!] });
      changed();
    },
    async send(message) {
      const wait = message.sendAt ? Date.parse(message.sendAt) - Date.now() : (message.holdSeconds ?? 0) * 1000;
      if (message.sendAt && wait <= 0) throw t("Waktu kirim sudah lewat. Pilih waktu lain.");
      if (!wait) throw t(NOT_SENT);
      const id = Date.now();
      outbox.push({ id, message, until: Date.now() + wait, stopped: false });
      changed();
      // setTimeout hanya mengenal 32 bit; jeda yang lebih panjang malah langsung jalan.
      if (wait < 2 ** 31) setTimeout(() => changed(), wait);
      return id;
    },
    async outbox(id, retry) {
      if (!retry) outbox = outbox.filter((o) => o.id !== id);
      changed();
    },
    async sendNow(id) {
      outbox = outbox.map((o) => (o.id === id ? { ...o, message: { ...o.message, sendAt: null }, until: 0 } : o));
      changed();
    },
    async loadOlder() { return 0; },
    async openByMessageId(messageId) {
      const id = messageId.trim().replace(/^<|>$/g, "");
      const hit = emails.find((m) => demoMessageId(m.id) === id);
      if (!hit) throw "Email asal tidak ditemukan";
      return hit;
    },
    async thread(threadId) { return emails.filter((m) => m.threadId === threadId); },
    async saveDraft() { throw t("Mode contoh: draft tidak disimpan ke server."); },
    async discardDraft() {},
    async davStatus() { return null; },
    async davConfigure() { throw new Error("Bukan akun IMAP"); },
    async davAllow() { throw new Error("Bukan akun IMAP"); },
    async capabilities() { return { contacts: true, calendars: true, vacation: true }; },
    async contacts(query, kind) {
      const list = searchContacts(query);
      return kind ? list.filter((c) => (c.kind ?? "individual") === kind) : list;
    },
    async importVcf(dataBase64) {
      const text = atob(dataBase64);
      const cards = text.split(/BEGIN:VCARD/i).slice(1);
      let created = 0;
      let skipped = 0;
      for (const card of cards) {
        const fn = /^FN:(.*)$/im.exec(card)?.[1]?.trim() ?? "";
        const email = /^EMAIL[^:]*:(.*)$/im.exec(card)?.[1]?.trim() ?? "";
        if ((!fn && !email) || (email && contacts.some((c) => c.emails.some((e) => e.value.toLowerCase() === email.toLowerCase())))) { skipped += 1; continue; }
        const id = `k${contacts.length + 1}`;
        contacts = [...contacts, { id, uid: `uid-${id}`, name: fn || email, emails: email ? [{ value: email }] : [], phones: [], organization: "", kind: "individual" }];
        created += 1;
      }
      changed();
      return { created, skipped };
    },
    async exportVcf() {
      return contacts.filter((c) => c.kind !== "group")
        .map((c) => ["BEGIN:VCARD", "VERSION:3.0", `FN:${c.name}`, ...c.emails.map((e) => `EMAIL:${e.value}`), "END:VCARD"].join("\r\n") + "\r\n").join("");
    },
    async duplicates() {
      const people = contacts.filter((c) => c.kind !== "group");
      const groups: Contact[][] = [];
      const used = new Set<string>();
      for (const a of people) {
        if (used.has(a.id)) continue;
        const keys = new Set(a.emails.map((e) => e.value.toLowerCase()));
        const same = people.filter((b) => b.id !== a.id && !used.has(b.id) && b.emails.some((e) => keys.has(e.value.toLowerCase())));
        if (same.length) { [a, ...same].forEach((c) => used.add(c.id)); groups.push([a, ...same]); }
      }
      return groups;
    },
    async mergeContacts(primaryId, otherIds) {
      const primary = contacts.find((c) => c.id === primaryId);
      if (!primary) throw "Kontak utama tidak ditemukan";
      const others = contacts.filter((c) => otherIds.includes(c.id));
      const emails = [...primary.emails];
      for (const o of others) for (const e of o.emails) if (!emails.some((x) => x.value.toLowerCase() === e.value.toLowerCase())) emails.push(e);
      const merged: Contact = { ...primary, emails, organization: primary.organization || others.find((o) => o.organization)?.organization || "" };
      contacts = contacts.filter((c) => !otherIds.includes(c.id)).map((c) => (c.id === primaryId ? merged : c));
      changed();
      return merged;
    },
    async saveContact(input) {
      const id = input.id ?? `k${contacts.length + 1}`;
      const saved: Contact = { id, uid: contacts.find((c) => c.id === id)?.uid ?? `uid-${id}`, name: input.name, emails: input.kind === "group" ? [] : input.emails, phones: input.kind === "group" ? [] : input.phones, organization: input.organization, kind: input.kind ?? "individual", members: input.members ?? [] };
      contacts = contacts.some((c) => c.id === id) ? contacts.map((c) => (c.id === id ? saved : c)) : [...contacts, saved];
      changed();
      return saved;
    },
    ...pim,
    async deleteContact(id) { contacts = contacts.filter((c) => c.id !== id); changed(); },
    async calendars() { return demoCalendars; },
    async calendarRange(from, to) { return expandDemo(from, to); },
    async getEvent(id) {
      const ev = demoPart(id);
      if (!ev) throw "Acara tidak ditemukan";
      return ev;
    },
    async saveEvent(input) {
      const [seri, kunci] = (input.id ?? "").split("#");
      if (kunci) {
        const lama = demoPart(input.id!);
        if (!lama) throw "Kejadian ini sudah tidak ada. Muat ulang kalendernya";
        const part: CalendarEvent = { ...lama, title: input.title, description: input.description, location: input.location, start: input.start, timeZone: input.timeZone, duration: input.duration, allDay: input.allDay,
          ...(input.alertChanged && { alerts: input.alertMinutes == null ? [] : [{ id: "a1", offsetSeconds: -input.alertMinutes * 60, absolute: null }] }) };
        demoEvents = demoEvents.map((e) => (e.id === seri ? { ...e, overrides: { ...demoOverrides(e), [kunci]: part } } : e));
        changed();
        return part;
      }
      const id = input.id ?? `ev${demoEvents.length + 1}`;
      const lama = demoEvents.find((e) => e.id === id);
      const tetap = input.recurrence === "keep" || input.recurrence === "adjust";
      const saved: CalendarEvent = {
        id, calendarId: input.calendarId, title: input.title, description: input.description, location: input.location,
        start: input.start, timeZone: input.timeZone, duration: input.duration, allDay: input.allDay,
        rules: input.rules ?? (input.repeat === "none" ? [] : [{ frequency: input.repeat, count: input.repeatCount }]),
        excluded: input.excluded ?? [], overrides: tetap ? input.overrides ?? lama?.overrides ?? null : null,
        participants: (input.attendees ?? []).length > 0
          ? [{ id: "p1", name: "", email: account, role: "owner", status: "accepted" }, ...(input.attendees ?? []).map((email, i) => ({ id: `p${i + 2}`, name: "", email, role: "attendee", status: "needs-action" }))]
          : lama?.participants ?? [],
        organizerEmail: account,
        alerts: input.alertMinutes == null ? [] : [{ id: "a1", offsetSeconds: -input.alertMinutes * 60, absolute: null }],
      };
      demoEvents = demoEvents.some((e) => e.id === id) ? demoEvents.map((e) => (e.id === id ? saved : e)) : [...demoEvents, saved];
      changed();
      return saved;
    },
    async deleteEvent(id) {
      const [seri, kunci] = id.split("#");
      demoEvents = kunci ? demoEvents.map((e) => (e.id === seri ? { ...e, excluded: [...e.excluded, kunci] } : e)) : demoEvents.filter((e) => e.id !== id);
      changed();
    },
    async invitationRespond(blobId, status) {
      if (!["accepted", "tentative", "declined"].includes(status)) throw "Jawaban tidak dikenal";
      const inv = demoInvitation(blobId);
      let ev = demoEvents.find((e) => e.uid === inv.uid);
      if (!ev) {
        ev = { id: `ev${demoEvents.length + 1}`, uid: inv.uid, calendarId: "cal1", title: inv.title, description: "", location: inv.location,
          start: inv.startLocal, timeZone: inv.timeZone, duration: inv.duration, allDay: false, rules: [], excluded: [], overrides: null,
          organizerEmail: "budi@contoh.test",
          participants: [{ id: "o", name: "Budi", email: "budi@contoh.test", role: "owner", status: "accepted" }, { id: "me", name: "", email: account, role: "attendee", status: "needs-action" }] };
        demoEvents = [...demoEvents, ev];
      }
      const updated: CalendarEvent = { ...ev, participants: (ev.participants ?? []).map((p) => (p.id === "me" ? { ...p, status } : p)) };
      demoEvents = demoEvents.map((e) => (e.id === updated.id ? updated : e));
      changed();
      return updated;
    },
    async importIcs(dataBase64) {
      if (!dataBase64) throw "Berkas kosong";
      return 0;
    },
    async pstPick() {
      return "/demo/arsip.pst";
    },
    async pstScan() {
      return [
        { id: "Inbox", name: "Inbox", depth: 0, count: 3, mail: true },
        { id: "Inbox/Proyek", name: "Proyek", depth: 1, count: 2, mail: true },
        { id: "Contacts", name: "Contacts", depth: 0, count: 5, mail: false, kind: "contacts" },
        { id: "Tasks", name: "Tasks", depth: 0, count: 2, mail: false, kind: "tasks" },
        { id: "Notes", name: "Notes", depth: 0, count: 3, mail: false, kind: "notes" },
        { id: "Journal", name: "Journal", depth: 0, count: 1, mail: false, kind: "other" },
      ];
    },
    async pstImport(_path, folders, _dest, onProgress) {
      const total = folders.length;
      for (let i = 1; i <= total; i++) onProgress({ done: i, total, folder: folders[i - 1] });
      return { imported: total, failed: 0, skipped: 0, cancelled: false, error: null, folder: "Impor arsip 2026-12-10 14.00" };
    },
    async pstCancel() {},
    async vacation() { return { ...demoVacation }; },
    async setVacation(value) { demoVacation = { ...value }; },
    async createFolder(name) {
      const id = `folder${demoFolders.length + 1}`;
      demoFolders = [...demoFolders, { id, name, role: null, unread: 0, total: 0 }];
      changed();
      return id;
    },
    async renameFolder(id, name) { demoFolders = demoFolders.map((f) => (f.id === id ? { ...f, name } : f)); changed(); },
    async deleteFolder(id) { demoFolders = demoFolders.filter((f) => f.id !== id); changed(); },
    async actionBulk(kind, ids, value, mailbox) {
      for (const id of ids) {
        if (kind === "destroy") emails = emails.filter((m) => m.id !== id);
        else emails = emails.map((m) => m.id !== id ? m : kind === "flag" ? { ...m, flagged: !!value } : kind === "seen" ? { ...m, unread: !value } : { ...m, mailboxIds: [mailbox!] });
      }
      changed();
    },
    async markFolderRead(mailbox) {
      let n = 0;
      const skip = new Set(mailbox === "inbox" ? snoozed.filter((s) => !s.returned).map((s) => s.id) : []);
      emails = emails.map((m) => (m.mailboxIds.includes(mailbox) && m.unread && !skip.has(m.id) ? (n += 1, { ...m, unread: false }) : m));
      changed();
      return n;
    },
    async labelList() { return demoLabels; },
    async labelSave(name, color) {
      checkDemoLabel(name);
      const slug = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "label";
      const def = { id: slug, name, color };
      demoLabels = [...demoLabels, def];
      changed();
      return def;
    },
    async labelRename(slug, name, color) {
      checkDemoLabel(name, slug);
      const def = demoLabels.find((l) => l.id === slug)!;
      const updated = { ...def, name, color: color ?? def.color };
      demoLabels = demoLabels.map((l) => (l.id === slug ? updated : l));
      changed();
      return updated;
    },
    async labelUses(slug) {
      const used = demoRules.filter((r) => r.actions.some((a) => a.kind === "label" && a.slug === slug));
      return { rules: used.map((r) => r.name), off: used.filter((r) => r.enabled && r.actions.every((a) => a.kind === "label" && a.slug === slug)).map((r) => r.name), foreign: false };
    },
    async labelDelete(slug) {
      const used = await this.labelUses(slug);
      demoRules = demoRules.map((r) => {
        const actions = r.actions.filter((a) => a.kind !== "label" || a.slug !== slug);
        return actions.length === r.actions.length ? r : { ...r, actions, enabled: r.enabled && actions.length > 0 };
      });
      demoLabels = demoLabels.filter((l) => l.id !== slug);
      emails = emails.map((m) => ({ ...m, keywords: m.keywords?.filter((k) => k !== `$label-${slug}`) }));
      changed();
      return used;
    },
    async snooze(ids, until) {
      if (until && Date.parse(until) <= Date.now()) throw "Pilih waktu yang belum lewat";
      const threads = emails.filter((m) => ids.includes(m.id)).map((m) => m.threadId || m.id);
      const list = emails.filter((m) => m.mailboxIds.includes("inbox") && threads.includes(m.threadId || m.id)).map((m) => m.id);
      if (!list.length) throw "Hanya email di Kotak Masuk yang bisa ditunda";
      const before = list.map((id) => { const old = snoozed.find((s) => s.id === id); return { id, until: old?.until ?? null, returned: !!old?.returned }; });
      setSnoozed(list, list.map((id) => ({ id, until, returned: false })));
      return before;
    },
    async snoozeUndo(before) { setSnoozed(before.map((b) => b.id), before); },
    async labelApply(ids, slug, value) {
      const key = `$label-${slug}`;
      emails = emails.map((m) => ids.includes(m.id)
        ? { ...m, keywords: value ? [...new Set([...(m.keywords ?? []), key])] : (m.keywords ?? []).filter((k) => k !== key) }
        : m);
      changed();
    },
    async searchAdvanced(filter) {
      const teks = (filter.text ?? "").toLowerCase();
      return emails.filter((m) => (!teks || `${m.fromName} ${m.subject} ${m.preview}`.toLowerCase().includes(teks))
        && (!filter.unread || m.unread)
        && (!filter.flagged || m.flagged)
        && (!filter.hasAttachment || m.hasAttachment)
        && (!filter.label || (m.keywords ?? []).includes(`$label-${filter.label}`)));
    },
    async savedSearches() { return demoSaved; },
    async saveSearch(name, query) {
      const item = { id: `s${demoSaved.length + 1}`, name, query };
      demoSaved = [...demoSaved, item];
      return item;
    },
    async deleteSearch(id) { demoSaved = demoSaved.filter((s) => s.id !== id); },
    async unsubscribe() { throw t("Mode contoh: tidak bisa berhenti berlangganan."); },
    async saveEml() { throw t("Mode contoh: tidak ada berkas."); },
    async emailSource(id) {
      const m = find(id);
      return { headers: [{ name: "Subject", value: m?.subject ?? "" }], text: m?.preview ?? "", truncated: false };
    },
    async saveAllAttachments() { throw t("Mode contoh: tidak ada berkas."); },
    async attachmentPreview() { return { kind: "none", mime: "application/octet-stream", data: "" }; },
    async trustedSenders() { return []; },
    async trustSender() { return []; },
    async sieveGet() { return { rules: demoRules, editable: true, otherActive: null, raw: null }; },
    async sieveSave(rules) { demoRules = rules; },
    async sieveBlockSender(email) {
      demoRules = [...demoRules, {
        id: `blokir-${demoRules.length + 1}`, name: `Blokir ${email}`, enabled: true, matchAll: true,
        conditions: [{ field: "from", op: "is", value: email }], actions: [{ kind: "moveTo", folder: "Junk" }], stop: false,
      }];
    },
    async quota() { return [{ used: 734003200, limit: 2147483648, name: "Akun" }]; },
    async autostartGet() { return false; },
    async autostartSet() {},
    subscribeDesktop() { return () => {}; },
    async identities() { return demoIdentities; },
    async identityUpdate(id, name, textSignature) {
      demoIdentities = demoIdentities.map((i) => (i.id === id ? { ...i, name, textSignature } : i));
      return demoIdentities.find((i) => i.id === id)!;
    },
    async undoSend(id) {
      const o = outbox.find((x) => x.id === id);
      if (!o) throw "Email sudah terkirim dan tidak bisa dibatalkan";
      o.stopped = true;
      changed();
      return o.message;
    },
    async sendReceipt() {},
    async emptyFolder(mailbox) {
      const n = emails.filter((m) => m.mailboxIds.includes(mailbox)).length;
      emails = emails.filter((m) => !m.mailboxIds.includes(mailbox));
      changed();
      return n;
    },
    async saveAttachment() { throw t("Mode contoh: tidak ada berkas."); },
    async openLink() {},
    async settings() { return { ...settings }; },
    async setSetting(key, value) { if (value.trim()) settings[key] = value; else delete settings[key]; },
    async sync() {},
    async logout() { return demoRemove(account, account); },
    async accounts() { return demoAccounts.map((a) => ({ ...a, current: a.email === account })); },
    async unified(limit) {
      return Promise.all(demoAccounts.map(async (a) => {
        const b = a.email === account ? this : other(a.email);
        const { folders, emails, outbox, waiting, snoozed } = await b.snapshot({ mailbox: null }, limit);
        return { account: a.email, folders, emails, outbox, waiting, snoozed, labels: await b.labelList() };
      }));
    },
    forAccount(email) { return email === account ? this : other(email); },
    async switchAccount(email) {
      const a = demoAccounts.find((x) => x.email === email);
      if (!a) throw "Akun tidak ditemukan";
      return demoInfo(a);
    },
    async addAccount(email) {
      const e = email.trim().toLowerCase();
      if (demoAccounts.some((a) => a.email === e)) throw "Akun ini sudah masuk.";
      const a = { email: e, server: "Mode contoh", unread: 0, current: false };
      demoAccounts = [...demoAccounts, a];
      return demoInfo(a);
    },
    async unsent(email) {
      const mine = email === account ? outbox : [];
      return { total: mine.length, scheduled: mine.filter((o) => !o.stopped && o.message.sendAt).length };
    },
    async removeAccount(email) { return demoRemove(account, email); },
    subscribeAccounts() { return () => {}; },
    async version() { return "contoh"; },
    async notificationPermission() { return null; },
    async cryptKeys() { return demoKeys; },
    async cryptGenerate(name, email, postQuantum) {
      const key = { ...demoKey(name, email, true, Math.random().toString(16).slice(2, 10).toUpperCase().padEnd(8, "0")), postQuantum };
      demoKeys = [...demoKeys, key];
      return key;
    },
    async cryptImport() { throw t("Mode contoh: tidak ada berkas."); },
    async cryptDelete(id) { demoKeys = demoKeys.filter((k) => k.id !== id); },
    async cryptExport() { throw t("Mode contoh: tidak ada berkas."); },
    async cryptCheck(_identityId, to) {
      const own = demoKeys.some((k) => k.mine);
      const list = to.split(/[,;]/).map((a) => (/<([^>]+)>/.exec(a)?.[1] ?? a).trim().toLowerCase()).filter((a) => /.@./.test(a));
      return [{ method: "pgp", canSign: own, canEncrypt: own, missing: list.filter((a) => !demoKeys.some((k) => k.emails.includes(a))) }];
    },
    async cryptLookup(emails) {
      return emails.map((email) => ({ email, key: email.endsWith(".test") ? demoKey("", email, false, "C41E08B7") : null, changed: false, problem: null }));
    },
    async cryptLookupSave(email, id) {
      const key = { ...demoKey(email, email, false, "C41E08B7"), id };
      demoKeys = [...demoKeys, key];
      return key;
    },
    async openNotificationSettings() { throw t("Hanya tersedia di aplikasi Lettra."); },
  };
}
