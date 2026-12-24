import type { Backend, Email, SnoozeBefore, UnifiedPart } from "./backend";
import { returnTimes, rowTime } from "../ui/snooze";

/** Pemisah akun dan id di kotak masuk gabungan; tidak bisa muncul di alamat email maupun id server. */
const SEP = "\u001f";
export const joinId = (account: string, id: string) => account + SEP + id;
/** Id tanpa akun berarti milik akun yang sedang dipilih. */
export function splitId(id: string): { account: string | null; id: string } {
  const at = id.indexOf(SEP);
  return at < 0 ? { account: null, id } : { account: id.slice(0, at), id: id.slice(at + 1) };
}

/** Tandai email dengan akun pemiliknya, supaya id yang sama di dua akun tidak tertukar. */
export const tagEmails = (account: string, list: Email[]): Email[] => list.map((m) => ({
  ...m, id: joinId(account, m.id), threadId: m.threadId && joinId(account, m.threadId), mailboxIds: m.mailboxIds.map((x) => joinId(account, x)),
}));

export const tagPart = (p: UnifiedPart): UnifiedPart => ({
  ...p, folders: p.folders.map((f) => ({ ...f, id: joinId(p.account, f.id) })),
  emails: tagEmails(p.account, p.emails), outbox: p.outbox.map((o) => ({ ...o, account: p.account })),
  waiting: tagEmails(p.account, p.waiting ?? []), snoozed: (p.snoozed ?? []).map((s) => ({ ...s, id: joinId(p.account, s.id) })),
});

/** Email semua akun, terbaru dulu; yang kembali dari tunda menurut jam kembalinya. Tiap akun membawa paling banyak `limit`, jadi potongan ini tidak bolong. */
export const mergeInbox = (parts: UnifiedPart[], limit: number): Email[] =>
  parts.flatMap((p) => { const back = returnTimes(p.snoozed); return p.emails.map((m) => ({ m, at: rowTime([m], back) })); })
    .sort((a, b) => b.at.localeCompare(a.at)).slice(0, limit).map((x) => x.m);

function byAccount(ids: string[]): Map<string | null, string[]> {
  const out = new Map<string | null, string[]>();
  for (const x of ids) { const { account, id } = splitId(x); out.set(account, [...(out.get(account) ?? []), id]); }
  return out;
}

/** Backend yang meneruskan tiap tindakan email ke akun pemiliknya, menurut akun di dalam id. */
export function routed(base: Backend): Backend {
  const others = new Map<string, Backend>();
  const raw = (account: string | null): Backend => {
    if (!account || account === base.account) return base;
    const other = base.forAccount?.(account);
    if (!other) throw "Akun tidak ditemukan";
    return other;
  };
  const target = (account: string | null, mailbox?: string) => {
    if (mailbox === undefined) return undefined;
    const to = splitId(mailbox);
    if ((to.account ?? base.account) !== (account ?? base.account)) throw "Email tidak bisa dipindah ke akun lain";
    return to.id;
  };
  const one = <A extends unknown[], R>(name: keyof Backend) => async (x: string, ...rest: A): Promise<R> => {
    const { account, id } = splitId(x);
    const b = raw(account) as unknown as Record<string, (id: string, ...rest: A) => Promise<R>>;
    return b[name as string](id, ...rest);
  };
  const routes: Partial<Backend> = {
    forAccount(email) {
      if (email === base.account) return self;
      let b = others.get(email);
      if (!b) { b = routed(raw(email)); others.set(email, b); }
      return b;
    },
    open: one("open"), saveEml: one("saveEml"), emailSource: one("emailSource"), saveAllAttachments: one("saveAllAttachments"),
    attachmentPreview: one("attachmentPreview"), saveAttachment: one("saveAttachment"), sendReceipt: one("sendReceipt"),
    loadOlder: one("loadOlder"), markFolderRead: one("markFolderRead"),
    async thread(threadId) {
      const { account, id } = splitId(threadId);
      const list = await raw(account).thread(id);
      return account ? tagEmails(account, list) : list;
    },
    async action(kind, x, value, mailbox) {
      const { account, id } = splitId(x);
      return raw(account).action(kind, id, value, target(account, mailbox));
    },
    async actionBulk(kind, ids, value, mailbox) {
      // Tujuan diperiksa untuk semua akun dulu, supaya tidak ada yang terpindah separuh.
      const jobs = [...byAccount(ids)].map(([account, list]) => ({ b: raw(account), list, to: target(account, mailbox) }));
      await Promise.all(jobs.map((j) => j.b.actionBulk(kind, j.list, value, j.to)));
    },
    async snooze(ids, until) {
      const jobs = [...byAccount(ids)];
      const done = await Promise.allSettled(jobs.map(async ([account, list]) => {
        const before = await raw(account).snooze(list, until);
        return account ? before.map((b) => ({ ...b, id: joinId(account, b.id) })) : before;
      }));
      const before = done.flatMap((d) => (d.status === "fulfilled" ? d.value : []));
      const failed = done.find((d) => d.status === "rejected");
      if (!failed) return before;
      // Satu akun gagal: yang lain dibatalkan, supaya tidak tertunda separuh tanpa bisa diurungkan.
      if (before.length) await routes.snoozeUndo!(before);
      throw failed.reason;
    },
    async snoozeUndo(before) {
      const groups = new Map<string | null, SnoozeBefore[]>();
      for (const b of before) { const { account, id } = splitId(b.id); groups.set(account, [...(groups.get(account) ?? []), { ...b, id }]); }
      await Promise.all([...groups].map(([account, list]) => raw(account).snoozeUndo(list)));
    },
    async labelApply(ids, slug, value) {
      await Promise.all([...byAccount(ids)].map(([account, list]) => raw(account).labelApply(list, slug, value)));
    },
  };
  const self: Backend = new Proxy(base, {
    get: (b, key) => (key in routes ? routes[key as keyof Backend] : Reflect.get(b, key)),
  });
  return self;
}
