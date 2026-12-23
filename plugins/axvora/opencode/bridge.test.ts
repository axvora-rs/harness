import { afterEach, describe, expect, test } from "bun:test"
import { chmodSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createBridge, createToolObserver, readConfig } from "./bridge"

const roots: string[] = []

function fakeHarness(script: string): string {
  const root = mkdtempSync(join(tmpdir(), "axvora-bridge-"))
  roots.push(root)
  const file = join(root, "fake-harness")
  writeFileSync(file, `#!/bin/sh\n${script}\n`)
  chmodSync(file, 0o755)
  return file
}

afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true })
})

describe("readConfig", () => {
  test("defaults and clamps untrusted options", () => {
    expect(readConfig({})).toEqual({
      command: "axvora-harness",
      args: ["plugin", "hook", "opencode"],
      timeoutMs: 1_500,
      maxOutputBytes: 32 * 1024,
    })
    const clamped = readConfig({ command: " ", timeoutMs: 10 ** 9, maxOutputBytes: 1 })
    expect(clamped.command).toBe("axvora-harness")
    expect(clamped.timeoutMs).toBe(5_000)
    expect(clamped.maxOutputBytes).toBe(1_024)
  })
})

describe("createBridge", () => {
  test("returns bounded context from a successful hook", async () => {
    const command = fakeHarness(`printf '{"event":"%s","context":"hello"}' "$4"`)
    const root = mkdtempSync(join(tmpdir(), "axvora-root-"))
    roots.push(root)
    const bridge = createBridge({ root, options: { command } })
    const result = await bridge.hook("SessionStart")
    expect(result).toEqual({ event: "SessionStart", session_id: null, tool: null, context: "hello" })
  })

  test("runs in the project root and forwards no secrets", async () => {
    process.env.AXVORA_TEST_SECRET = "must-not-leak"
    const command = fakeHarness(`printf '{"context":"%s|%s"}' "$(pwd)" "\${AXVORA_TEST_SECRET:-unset}"`)
    const root = mkdtempSync(join(tmpdir(), "axvora-root-"))
    roots.push(root)
    const bridge = createBridge({ root, options: { command } })
    const result = await bridge.hook("UserPromptSubmit")
    delete process.env.AXVORA_TEST_SECRET
    expect(result?.context).toBe(`${realpathSync(root)}|unset`)
  })

  test("fails open on a non-zero exit", async () => {
    const command = fakeHarness(`exit 3`)
    const bridge = createBridge({ root: tmpdir(), options: { command } })
    expect(await bridge.hook("Stop")).toBeNull()
  })

  test("fails open on malformed output", async () => {
    const command = fakeHarness(`printf 'not json'`)
    const bridge = createBridge({ root: tmpdir(), options: { command } })
    expect(await bridge.hook("Stop")).toBeNull()
  })

  test("kills a hung hook at the timeout", async () => {
    const command = fakeHarness(`sleep 5`)
    const bridge = createBridge({ root: tmpdir(), options: { command, timeoutMs: 250 } })
    const started = Date.now()
    expect(await bridge.hook("Stop")).toBeNull()
    expect(Date.now() - started).toBeLessThan(2_000)
  })

  test("kills a hook that exceeds the output bound", async () => {
    const command = fakeHarness(`printf '{"context":"%s"}' "$(printf '%4000s' '' | tr ' ' a)"`)
    const bridge = createBridge({ root: tmpdir(), options: { command, maxOutputBytes: 1_024 } })
    expect(await bridge.hook("Stop")).toBeNull()
  })

  test("disabled bridge runs nothing", async () => {
    const bridge = createBridge({ root: tmpdir(), options: { enabled: false } })
    expect(bridge.enabled).toBe(false)
    expect(await bridge.hook("SessionStart")).toBeNull()
  })
})

describe("createToolObserver", () => {
  test("deduplicates, keeps recency, and bounds memory", () => {
    const observer = createToolObserver(3)
    for (const tool of ["read", "edit", "read", "bash", "grep"]) observer.observe(tool)
    expect(observer.snapshot()).toEqual(["read", "bash", "grep"])
  })
})
