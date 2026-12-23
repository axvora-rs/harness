// Bounded bridge from an OpenCode plugin hook to the AXVORA harness CLI.
//
// Security properties:
// - no shell: the command is spawned with an argument vector;
// - a minimal environment (no credentials or provider keys) is forwarded;
// - the project root always comes from the OpenCode location, never from
//   plugin options or hook payloads;
// - stdout is byte-bounded and the child is killed on timeout or overflow;
// - every failure is fail-open: a hook returns null instead of breaking the
//   user's session.

import { spawn } from "node:child_process"

export type HookEvent =
  | "SessionStart"
  | "UserPromptSubmit"
  | "PreToolUse"
  | "PostToolUse"
  | "PreCompact"
  | "PostCompact"
  | "SubagentStart"
  | "SubagentStop"
  | "Stop"
  | "SessionEnd"
  | "Interrupt"

export interface HookResult {
  event: string
  session_id: string | null
  tool: string | null
  context: string | null
}

export interface BridgeOptions {
  /** Project root; always the OpenCode location directory. */
  root: string
  /** Raw plugin options from OpenCode configuration. */
  options?: Record<string, unknown>
}

const DEFAULT_TIMEOUT_MS = 1_500
const MAX_TIMEOUT_MS = 5_000
const DEFAULT_MAX_OUTPUT_BYTES = 32 * 1024
const MAX_OUTPUT_BYTES = 256 * 1024
const MAX_CONTEXT_CHARS = 8_000
const ENV_ALLOWLIST = [
  "PATH",
  "HOME",
  "TMPDIR",
  "TEMP",
  "TMP",
  "LANG",
  "LC_ALL",
  "SystemRoot",
  "USERPROFILE",
  "PATHEXT",
  "ComSpec",
]

export interface Bridge {
  readonly enabled: boolean
  hook(event: HookEvent, payload?: Record<string, unknown>): Promise<HookResult | null>
}

interface BridgeConfig {
  command: string
  args: string[]
  timeoutMs: number
  maxOutputBytes: number
}

function numberOption(value: unknown, fallback: number, min: number, max: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback
  return Math.min(max, Math.max(min, Math.trunc(value)))
}

function stringOption(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() !== "" ? value : undefined
}

export function readConfig(options: Record<string, unknown> = {}): BridgeConfig {
  return {
    command: stringOption(options.command) ?? "axvora-harness",
    args: ["plugin", "hook", "opencode"],
    timeoutMs: numberOption(options.timeoutMs, DEFAULT_TIMEOUT_MS, 250, MAX_TIMEOUT_MS),
    maxOutputBytes: numberOption(options.maxOutputBytes, DEFAULT_MAX_OUTPUT_BYTES, 1_024, MAX_OUTPUT_BYTES),
  }
}

function childEnv(): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = {}
  for (const key of ENV_ALLOWLIST) {
    const value = process.env[key]
    if (value !== undefined) env[key] = value
  }
  return env
}

interface RunResult {
  code: number | null
  stdout: string
  timedOut: boolean
  overflow: boolean
}

function run(config: BridgeConfig, root: string, event: HookEvent, input: string): Promise<RunResult> {
  return new Promise((resolve) => {
    let settled = false
    let stdout = ""
    let overflow = false
    const child = spawn(config.command, [...config.args, event], {
      cwd: root,
      env: childEnv(),
      shell: false,
      windowsHide: true,
      stdio: ["pipe", "pipe", "pipe"],
    })
    const finish = (result: RunResult) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      resolve(result)
    }
    const timer = setTimeout(() => {
      child.kill("SIGKILL")
      finish({ code: null, stdout, timedOut: true, overflow })
    }, config.timeoutMs)
    child.on("error", () => finish({ code: null, stdout: "", timedOut: false, overflow: false }))
    child.stdout.on("data", (chunk: Buffer) => {
      if (overflow) return
      if (Buffer.byteLength(stdout) + chunk.length > config.maxOutputBytes) {
        overflow = true
        child.kill("SIGKILL")
        return
      }
      stdout += chunk.toString("utf8")
    })
    // stderr is drained but never surfaced: it may contain project paths.
    child.stderr.resume()
    child.on("close", (code) => finish({ code, stdout, timedOut: false, overflow }))
    child.stdin.on("error", () => {})
    child.stdin.end(input)
  })
}

function parseResult(stdout: string): HookResult | null {
  try {
    const value: unknown = JSON.parse(stdout)
    if (typeof value !== "object" || value === null) return null
    const record = value as Record<string, unknown>
    const context =
      typeof record.context === "string" && record.context !== ""
        ? record.context.slice(0, MAX_CONTEXT_CHARS)
        : null
    return {
      event: typeof record.event === "string" ? record.event : "",
      session_id: typeof record.session_id === "string" ? record.session_id : null,
      tool: typeof record.tool === "string" ? record.tool : null,
      context,
    }
  } catch {
    return null
  }
}

export function createBridge({ root, options = {} }: BridgeOptions): Bridge {
  const config = readConfig(options)
  const enabled = options.enabled !== false
  return {
    enabled,
    async hook(event, payload = {}) {
      if (!enabled) return null
      const input = JSON.stringify({ ...payload, hook_event_name: event })
      const result = await run(config, root, event, input)
      if (result.timedOut || result.overflow || result.code !== 0) return null
      return parseResult(result.stdout)
    },
  }
}

// Bounded in-memory observation: no subprocess per tool call. The snapshot is
// attached to the next Stop/compaction event instead.
export interface ToolObserver {
  observe(tool: string): void
  snapshot(): string[]
}

export function createToolObserver(limit = 32): ToolObserver {
  const seen: string[] = []
  return {
    observe(tool) {
      if (typeof tool !== "string" || tool === "") return
      const index = seen.indexOf(tool)
      if (index !== -1) seen.splice(index, 1)
      seen.push(tool)
      if (seen.length > limit) seen.shift()
    },
    snapshot() {
      return [...seen]
    },
  }
}
