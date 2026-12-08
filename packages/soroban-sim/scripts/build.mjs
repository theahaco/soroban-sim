// Build the npm package: the component for each host protocol (the README's
// recipe: cargo for wasm32-wasip2, then Jco), the TypeScript sources, and the
// generated bindings beside them in dist/.
import { execFileSync } from "node:child_process";
import { cpSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const pkg = join(dirname(fileURLToPath(import.meta.url)), "..");
const root = join(pkg, "..", "..");
const run = (command, args, cwd) => execFileSync(command, args, { cwd, stdio: "inherit" });

// Each host protocol's component, and where its bindings go under src/ and dist/.
const builds = [
  { crate: "soroban-sim-component", wasm: "soroban_sim_component.wasm", out: "generated" },
  { crate: "soroban-sim-component-p30", wasm: "soroban_sim_component_p30.wasm", out: "generated/p30" },
];

const crates = builds.flatMap((b) => ["-p", b.crate]);
run("cargo", ["build", ...crates, "--target", "wasm32-wasip2", "--release", "--locked"], root);
for (const b of builds) {
  const wasm = join(root, "target", "wasm32-wasip2", "release", b.wasm);
  const out = join(pkg, "src", b.out);
  rmSync(out, { recursive: true, force: true });
  run("pnpm", ["exec", "jco", "transpile", wasm, "-o", out, "--name", "soroban-sim-component", "--no-nodejs-compat"], root);
}
rmSync(join(pkg, "dist"), { recursive: true, force: true });
run("pnpm", ["exec", "tsc", "-p", "tsconfig.build.json"], pkg);
cpSync(join(pkg, "src", "generated"), join(pkg, "dist", "generated"), { recursive: true });
console.log("Built dist/ with the protocol-29 and protocol-30 components");
