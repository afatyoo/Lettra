import { expect, it } from "vitest";
import { demoBackend } from "./backend";

it("mode contoh yang dibuka lagi setelah semua akunnya keluar punya akun lagi", async () => {
  const b = demoBackend();
  for (const a of await b.accounts()) await b.removeAccount(a.email);
  expect(await b.accounts()).toEqual([]);
  expect((await demoBackend().accounts()).filter((a) => a.current)).toHaveLength(1);
});
