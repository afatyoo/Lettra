/** Rencana membuka email yang diminta dari luar (notifikasi atau tautan). */

export type OpenTarget = { id: string; mailboxId: string };
export type OpenPlan = { action: "select" } | { action: "switch"; mailbox: string };

export function planOpenEmail(currentIds: string[], target: OpenTarget): OpenPlan {
  if (currentIds.includes(target.id)) return { action: "select" };
  return { action: "switch", mailbox: target.mailboxId };
}
