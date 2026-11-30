/**
 * Smoke-test a built Cantrip.app's spell host: that the runtime inside it, pruned by
 * prune-runtime.sh, still has everything Cantrip loads. bundle.sh runs it with the app's own bun:
 *
 *   Cantrip.app/Contents/Resources/bun/bun scripts/smoke-bundle.ts Cantrip.app
 *
 * 1. Starts the host from inside the app, as the app does, on a scratch HOME and grimoire with
 *    two example spells enabled; waits for them to load (through the grimoire's links to the
 *    host's `cantrip` and `effect`), runs one, and closes stdin to shut it down cleanly.
 * 2. Imports the agent (`src/agent/Tardigrade.ts`, which pulls in tardie) and every model
 *    provider tardie loads on demand, plus what its virtual workspaces load lazily.
 */
import * as fs from "node:fs"
import * as os from "node:os"
import * as path from "node:path"

const app = path.resolve(process.argv[2] ?? "build/Cantrip.app")
const resources = path.join(app, "Contents", "Resources")
const bun = path.join(resources, "bun", "bun")
const runtime = path.join(resources, "runtime")
const enabled = ["hello", "uuid"]

const fail = (message: string): never => {
  console.error(`✗ smoke test: ${message}`)
  process.exit(1)
}

const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "cantrip-smoke-"))
try {
  // 1. The host, with a grimoire of example spells.
  const grimoire = path.join(scratch, "grimoire")
  fs.mkdirSync(grimoire, { recursive: true })
  for (const id of enabled) fs.copyFileSync(path.join(resources, "grimoire", `${id}.ts`), path.join(grimoire, `${id}.ts`))
  fs.writeFileSync(path.join(grimoire, "spells.json"), JSON.stringify({ enabled }))

  const host = Bun.spawn([bun, path.join(runtime, "src", "host", "main.ts")], {
    cwd: path.join(runtime, "src", "host"),
    env: {
      PATH: `${path.dirname(bun)}:/usr/bin:/bin:/usr/sbin:/sbin`,
      HOME: scratch,
      NO_COLOR: "1",
      CANTRIP_GRIMOIRE: grimoire,
      CANTRIP_BIN_DIR: path.join(scratch, "bin"),
      CANTRIP_AGENT_DATA: path.join(scratch, "agent")
    },
    stdin: "pipe",
    stdout: "pipe",
    stderr: "pipe"
  })
  const timer = setTimeout(() => host.kill(), 30_000)

  // The host's stdout, one protocol message per line (only the fields checked here).
  type Message = {
    readonly type: string
    readonly session?: string
    readonly errors?: ReadonlyArray<string>
    readonly entries?: ReadonlyArray<{ readonly id: string; readonly enabled: boolean }>
    readonly commands?: ReadonlyArray<{ readonly id: string; readonly title: string }>
  }
  const reader = host.stdout.pipeThrough(new TextDecoderStream()).getReader()
  const seen: Array<Message> = []
  let partial = ""
  const wait = async (test: (m: Message) => boolean): Promise<Message | undefined> => {
    for (;;) {
      const found = seen.find(test)
      if (found) return found
      const { value, done } = await reader.read()
      if (done) return undefined
      const lines = (partial + value).split("\n")
      partial = lines.pop() ?? ""
      for (const line of lines) if (line.trim()) seen.push(JSON.parse(line) as Message)
    }
  }

  const commands = (await wait((m) => m.type === "commands")) ?? fail("the host exited before listing spells")
  const errors = commands.errors ?? []
  if (errors.length) fail(`spells failed to load: ${errors.join("; ")}`)
  const on = (commands.entries ?? []).filter((e) => e.enabled).map((e) => e.id).sort()
  if (JSON.stringify(on) !== JSON.stringify([...enabled].sort())) fail(`enabled entries: ${on.join(", ")}`)
  const spellbook = (commands.commands ?? []).find((c) => c.title === "Spellbook") ??
    fail("the hello spell's command is missing")

  host.stdin.write(`${JSON.stringify({ type: "run", session: "smoke", command: spellbook.id })}\n`)
  host.stdin.flush()
  const rendered = await wait((m) => m.type === "render" && m.session === "smoke")
  if (!rendered) fail("running the hello spell rendered nothing")

  host.stdin.end()
  const code = await host.exited
  clearTimeout(timer)
  if (code !== 0) {
    console.error(await new Response(host.stderr).text())
    fail(`the host exited with ${code}`)
  }
  console.log(`  host: loaded ${on.join(", ")}, ran Spellbook, shut down cleanly`)

  // 2. The agent and what tardie imports on demand.
  const agent = Bun.spawn([bun, "-e", `
    const agent = await import(${JSON.stringify(path.join(runtime, "src", "agent", "Tardigrade.ts"))})
    if (!agent.make) throw new Error("Tardigrade.ts has no make")
    for (const provider of ["anthropic", "openai", "codex", "openai-compat", "openrouter"]) {
      // As tardie's providerLayer does: by path, beside its own layer.ts.
      const loaded = await import("./node_modules/tardie/src/model/providers/" + provider + ".ts")
      if (typeof loaded.providerLayer !== "function") throw new Error(provider + " has no providerLayer")
    }
    const { Bash } = await import("just-bash/browser")
    const out = await new Bash().exec("echo hi | tr a-z A-Z")
    if (out.stdout.trim() !== "HI") throw new Error("just-bash: " + JSON.stringify(out))
  `], { cwd: runtime, env: { PATH: process.env.PATH, HOME: scratch }, stdout: "inherit", stderr: "inherit" })
  if ((await agent.exited) !== 0) fail("the agent didn't import")
  console.log("  agent: Tardigrade, its providers and just-bash import")
} finally {
  fs.rmSync(scratch, { recursive: true, force: true })
}
