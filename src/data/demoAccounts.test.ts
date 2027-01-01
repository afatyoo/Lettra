import { expect, it } from "vitest";
import { demoBackend } from "./backend";

it("mode contoh yang dibuka lagi setelah semua akunnya keluar punya akun lagi", async () => {
  const b = demoBackend();
  for (const a of await b.accounts()) await b.removeAccount(a.email);
  expect(await b.accounts()).toEqual([]);
  expect((await demoBackend().accounts()).filter((a) => a.current)).toHaveLength(1);
});

it("layar yang ditutup tidak menghentikan kabar untuk layar lain", async () => {
  const b = demoBackend();
  let list = 0, other = 0;
  b.subscribe(() => { list += 1; }, () => {});
  const close = b.subscribe(() => { other += 1; }, () => {});
  close();
  await b.actionBulk("seen", ["e1"], true);
  expect([list, other]).toEqual([1, 0]);
});
