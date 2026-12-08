// Install the packed package into an empty project outside the workspace and
// call it through its published entry points, as a consumer would. Run after
// `pnpm build`: node scripts/check-packed.mjs
//
// The generated glue loads each component's wasm with fetch(), as in a
// browser. Node cannot fetch file: URLs, so the consumer serves them.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const pkg = join(dirname(fileURLToPath(import.meta.url)), "..");
const consumer = mkdtempSync(join(tmpdir(), "soroban-sim-consumer-"));
const run = (command, args, cwd) => execFileSync(command, args, { cwd, stdio: "inherit" });
try {
  run("pnpm", ["pack", "--pack-destination", consumer], pkg);
  const tarball = readdirSync(consumer).find((f) => f.endsWith(".tgz"));
  writeFileSync(join(consumer, "package.json"), JSON.stringify({ name: "consumer", private: true, type: "module" }));
  run("npm", ["install", "--no-audit", "--no-fund", `./${tarball}`], consumer);
  writeFileSync(
    join(consumer, "consume.mjs"),
    `
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
const networkFetch = globalThis.fetch;
globalThis.fetch = async (url, init) => {
  const u = new URL(url);
  if (u.protocol !== "file:") return networkFetch(url, init);
  return new Response(await readFile(u), { headers: { "content-type": "application/wasm" } });
};
const { Account, Keypair, Networks, Operation, StrKey, TransactionBuilder } = await import("@stellar/stellar-sdk");
const root = await import("@theahaco/soroban-sim");
const browser = await import("@theahaco/soroban-sim/browser");
const p29 = await import("@theahaco/soroban-sim/component");
const p30 = await import("@theahaco/soroban-sim/component/p30");
assert.equal(typeof root.checkAuthorization, "function");
assert.equal(typeof root.SorobanSimulator, "function");
assert.equal(browser.TESTNET_PASSPHRASE, Networks.TESTNET);

const tx = new TransactionBuilder(new Account(Keypair.random().publicKey(), "1"), { fee: "100", networkPassphrase: Networks.TESTNET })
  .addOperation(Operation.invokeContractFunction({ contract: StrKey.encodeContract(Buffer.alloc(32, 7)), function: "add", args: [] }))
  .setTimeout(0)
  .build();
const request = (protocolVersion) => ({
  networkPassphrase: Networks.TESTNET,
  transactionXdr: tx.toEnvelope().toXDR(),
  ledger: { protocolVersion, sequenceNumber: 100, closeTime: 1n, baseReserve: 5000000, entries: [], knownAbsentKeys: [] },
});
const error = (call) => { try { call(); } catch (e) { return String(e.payload ?? e.message); } assert.fail("expected an error"); };
for (const [protocol, component, other] of [[29, p29, 30], [30, p30, 29]]) {
  assert.equal(component.runFixture().length, 388, \`p\${protocol} runs the golden fixture\`);
  // An empty ledger lacks the network settings: the build for this protocol asks for them.
  assert.equal(component.checkAuthorization(request(protocol)).tag, "needs-state");
  assert.match(error(() => component.checkAuthorization(request(other))), new RegExp(\`runs protocol \${protocol}\`));
}
console.log("The packed package serves the protocol-29 and protocol-30 components to a consumer");
`,
  );
  run("node", ["consume.mjs"], consumer);
} finally {
  rmSync(consumer, { recursive: true, force: true });
}
