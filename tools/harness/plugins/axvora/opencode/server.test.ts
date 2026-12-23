// Adapter integration without the real OpenCode host: a stub `@opencode/plugin`
// module is resolved from a temp directory, hooks are captured, and one context
// hook is driven end to end through a fake harness executable.

import { afterEach, describe, expect, test } from "bun:test"
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { pathToFileURL } from "node:url"

const roots: string[] = []

afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true })
})

function fixture() {
  const dir = mkdtempSync(join(tmpdir(), "axvora-server-"))
  roots.push(dir)
  copyFileSync(join(import.meta.dir, "server.ts"), join(dir, "server.ts"))
  copyFileSync(join(import.meta.dir, "bridge.ts"), join(dir, "bridge.ts"))
  const sdk = join(dir, "node_modules", "@opencode", "plugin")
  mkdirSync(sdk, { recursive: true })
  writeFileSync(join(sdk, "package.json"), JSON.stringify({ name: "@opencode/plugin", type: "module", main: "./index.ts" }))
  writeFileSync(join(sdk, "index.ts"), "export const Plugin = { define: (plugin) => plugin }\n")
  const harness = join(dir, "fake-harness")
  writeFileSync(harness, `#!/bin/sh\nprintf '{"event":"%s","context":"hello from harness"}' "$4"\n`)
  chmodSync(harness, 0o755)
  return { dir, harness }
}

describe("OpenCode adapter", () => {
  test("registers bounded hooks and injects context", async () => {
    const { dir, harness } = fixture()
    const module = await import(pathToFileURL(join(dir, "server.ts")).href)
    const plugin = module.default
    expect(plugin.id).toBe("axvora.harness")

    const hooks = new Map<string, (event: any) => unknown>()
    const ctx = {
      location: { directory: dir },
      options: { command: harness },
      session: {
        hook: async (name: string, callback: (event: any) => unknown) => {
          hooks.set(name, callback)
        },
      },
      tool: {
        hook: async (name: string, callback: (event: any) => unknown) => {
          hooks.set(`tool:${name}`, callback)
        },
      },
    }
    await plugin.setup(ctx)

    expect([...hooks.keys()]).toEqual([
      "context",
      "compaction",
      "tool:execute.before",
      "experimental.idle",
    ])

    const event = { sessionID: "ses_1", system: [] as Array<{ type: string; text: string }> }
    await hooks.get("context")!(event)
    expect(event.system).toEqual([{ type: "text", text: "hello from harness" }])

    // The observer is in-memory: a tool call never spawns a process.
    hooks.get("tool:execute.before")!({ tool: "edit" })
    hooks.get("tool:execute.before")!({ tool: "edit" })
    hooks.get("tool:execute.before")!({ tool: "bash" })
  })
})
