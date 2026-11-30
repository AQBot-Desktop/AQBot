import assert from "node:assert/strict";
import test from "node:test";

import { parseDeveloperIdIdentities, resolveSigningIdentity } from "./signing-identity.mjs";

const output = `  1) 3DFB464C3E80311966CFDF12FD24100AA3C37738 "AQBot Dev"
  2) 0123456789ABCDEF0123456789ABCDEF01234567 "Developer ID Application: Example Corp (ABCDE12345)"
  3) 319F9217A02978A18033419A6023046CEB2825CA "Apple Development: someone@example.com (ZZZZZ99999)"
     3 valid identities found
`;

test("only Developer ID Application identities are selected for signing", () => {
  assert.deepEqual(parseDeveloperIdIdentities(output), [
    {
      hash: "0123456789ABCDEF0123456789ABCDEF01234567",
      name: "Developer ID Application: Example Corp (ABCDE12345)",
    },
  ]);
});

test("no Developer ID identity yields an empty list", () => {
  assert.deepEqual(parseDeveloperIdIdentities("     0 valid identities found\n"), []);
});

test("an explicit identity override bypasses keychain discovery", () => {
  assert.deepEqual(resolveSigningIdentity("-"), { hash: "-", name: "-" });
});
