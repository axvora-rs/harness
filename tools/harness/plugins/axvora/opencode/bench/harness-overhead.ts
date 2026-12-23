// Reproducible overhead measurement for the native plugin path.
// Run from a project root with the harness binary on PATH:
//   bun /path/to/harness-overhead.ts [iterations]
// Optional: AXVORA_HARNESS=/path/to/axvora-harness

import { spawn } from "node:child_process"

const iterations = Math.max(5, Number(process.argv[2] ?? 20))
const binary = process.env.AXVORA_HARNESS ?? "axvora-harness"
const root = process.cwd()

interface Sample {
  ms: number
  bytes: number
}

function run(args: string[], input: string, timeoutMs = 5_000): Promise<Sample> {
  return new Promise((resolve, reject) => {
    const started = performance.now()
    const child = spawn(binary, args, { cwd: root, shell: false, stdio: ["pipe", "pipe", "pipe"] })
    let bytes = 0
    const timer = setTimeout(() => {
      child.kill("SIGKILL")
      reject(new Error(`timeout: ${args.join(" ")}`))
    }, timeoutMs)
    child.stdout.on("data", (chunk: Buffer) => {
      bytes += chunk.length
    })
    child.stderr.resume()
    child.on("error", (error) => {
      clearTimeout(timer)
      reject(error)
    })
    child.on("close", (code) => {
      clearTimeout(timer)
      if (code === 0) resolve({ ms: performance.now() - started, bytes })
      else reject(new Error(`exit ${code}: ${args.join(" ")}`))
    })
    child.stdin.end(input)
  })
}

function percentile(sorted: number[], p: number): number {
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * p))]
}

function summarize(samples: Sample[]) {
  const times = samples.map((sample) => sample.ms).sort((a, b) => a - b)
  const mean = times.reduce((sum, value) => sum + value, 0) / times.length
  return {
    n: times.length,
    mean_ms: Number(mean.toFixed(2)),
    p50_ms: Number(percentile(times, 0.5).toFixed(2)),
    p95_ms: Number(percentile(times, 0.95).toFixed(2)),
    p99_ms: Number(percentile(times, 0.99).toFixed(2)),
    max_ms: Number(times[times.length - 1].toFixed(2)),
    mean_response_bytes: Math.round(
      samples.reduce((sum, sample) => sum + sample.bytes, 0) / samples.length,
    ),
  }
}

async function series(event: string, payload: unknown): Promise<Sample[]> {
  const samples: Sample[] = []
  for (let index = 0; index < iterations; index++) {
    samples.push(
      await run(["plugin", "hook", "codex", event], JSON.stringify(payload)),
    )
  }
  return samples
}

async function mcpStartup(): Promise<Sample> {
  return new Promise((resolve, reject) => {
    const started = performance.now()
    const child = spawn(binary, ["mcp", "serve"], {
      cwd: root,
      shell: false,
      stdio: ["pipe", "pipe", "pipe"],
    })
    let bytes = 0
    let lines = ""
    const timer = setTimeout(() => {
      child.kill("SIGKILL")
      reject(new Error("mcp startup timeout"))
    }, 5_000)
    child.stdout.on("data", (chunk: Buffer) => {
      bytes += chunk.length
      lines += chunk.toString("utf8")
      if (lines.split("\n").filter(Boolean).length < 2) return
      clearTimeout(timer)
      child.kill("SIGKILL")
      resolve({ ms: performance.now() - started, bytes })
    })
    child.stderr.resume()
    child.on("error", reject)
    child.stdin.write(
      `${JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {} } })}\n`,
    )
    child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/list" })}\n`)
  })
}

async function manualStatus(): Promise<Sample[]> {
  const samples: Sample[] = []
  for (let index = 0; index < iterations; index++) {
    samples.push(await run(["--json", "status"], ""))
  }
  return samples
}

const sessionStart = await series("SessionStart", { session_id: "bench" })
const promptSubmit = await series("UserPromptSubmit", { session_id: "bench" })
const compaction = await series("PreCompact", { session_id: "bench" })
const manual = await manualStatus()
const mcp = await mcpStartup()

console.log(
  JSON.stringify(
    {
      root,
      binary,
      iterations,
      hook_session_start: summarize(sessionStart),
      hook_user_prompt_submit: summarize(promptSubmit),
      hook_pre_compact: summarize(compaction),
      manual_json_status: summarize(manual),
      mcp_initialize_and_tools_list: {
        ms: Number(mcp.ms.toFixed(2)),
        response_bytes: mcp.bytes,
      },
      note: "One subprocess per hook. No model call and no network. Compare hook_user_prompt_submit with manual_json_status for routing/context overhead.",
    },
    null,
    2,
  ),
)
