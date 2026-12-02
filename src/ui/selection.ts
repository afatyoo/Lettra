/** Model pilihan banyak email. Semua fungsi murni dan tidak mengubah masukan. */

export type Selection = { ids: Set<string>; anchor: string | null };

export const clear = (): Selection => ({ ids: new Set(), anchor: null });

export function toggle(sel: Selection, id: string): Selection {
  const ids = new Set(sel.ids);
  if (ids.has(id)) {
    ids.delete(id);
    return { ids, anchor: id };
  }
  ids.add(id);
  return { ids, anchor: id };
}

/** Pilih dari `anchor` sampai `toId` mengikuti urutan daftar, inklusif. */
export function range(sel: Selection, orderedIds: string[], toId: string): Selection {
  const anchor = sel.anchor ?? toId;
  const from = orderedIds.indexOf(anchor);
  const to = orderedIds.indexOf(toId);
  if (from === -1 || to === -1) {
    return { ids: new Set([...sel.ids, toId]), anchor: toId };
  }
  const [start, end] = from <= to ? [from, to] : [to, from];
  const ids = new Set(sel.ids);
  for (let i = start; i <= end; i += 1) ids.add(orderedIds[i]);
  return { ids, anchor };
}

export function selectAll(orderedIds: string[]): Selection {
  return { ids: new Set(orderedIds), anchor: orderedIds[0] ?? null };
}

/** Buang id yang sudah tidak ada di daftar. */
export function prune(sel: Selection, orderedIds: string[]): Selection {
  const ada = new Set(orderedIds);
  const ids = new Set([...sel.ids].filter((id) => ada.has(id)));
  const anchor = sel.anchor && ada.has(sel.anchor) ? sel.anchor : null;
  return { ids, anchor };
}
