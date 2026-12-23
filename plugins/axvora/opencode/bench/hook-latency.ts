// Reproducible hook-overhead measurement: process spawn + bounded bridge.
// Run with `bun bench/hook-latency.ts [iterations]`.

import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createBridge } from "../bridge"

const iterations = Math.max(5, Number(process.argv[2] ?? 20))
const root = mkdtempSync(join(tmpdir(), "axvora-bench-"))
const command = join(root, "fake-harness")
writeFileSync(command, `#!/bin/sh\nprintf '{"event":"%s","context":"ok"}' "$4"\n`)
chmodSync(command, 0o755)

const samples: number[] = []
try {
  const bridge = createBridge({ root, options: { command } })
  for (let index = 0; index < iterations; index++) {
    const started = performance.now()
    const result = await bridge.hook("SessionStart", { session_id: "bench" })
    if (!result) throw new Error("hook failed")
    samples.push(performance.now() - started)
  }
} finally {
  rmSync(root, { recursive: true, force: true })
}

samples.sort((a, b) => a - b)
const mean = samples.reduce((sum, value) => sum + value, 0) / samples.length
const percentile = (p: number) => samples[Math.min(samples.length - 1, Math.floor(samples.length * p))]
console.log(
  JSON.stringify(
    {
      iterations,
      mean_ms: Number(mean.toFixed(2)),
      p50_ms: Number(percentile(0.5).toFixed(2)),
      p95_ms: Number(percentile(0.95).toFixed(2)),
      max_ms: Number(samples[samples.length - 1].toFixed(2)),
      note: "Includes one subprocess spawn per hook; no model call and no network.",
    },
    null,
    2,
  ),
)
