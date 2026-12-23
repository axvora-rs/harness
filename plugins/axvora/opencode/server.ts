// OpenCode V2 adapter for the AXVORA Harness plugin.
//
// This file is deliberately thin: every decision lives in the Rust harness,
// invoked through `axvora-harness plugin hook opencode <Event>`. The adapter
// only maps OpenCode lifecycle points onto that contract and injects the
// bounded context the harness returns. It never launches another OpenCode
// process, never calls a model, and never blocks a tool call on subprocesses.

import { Plugin } from "@opencode/plugin"
import { createBridge, createToolObserver } from "./bridge"

const MAX_TRACKED_SESSIONS = 64

export default Plugin.define({
  id: "axvora.harness",
  setup: async (ctx) => {
    const bridge = createBridge({ root: ctx.location.directory, options: ctx.options })
    if (!bridge.enabled) return
    const observer = createToolObserver()
    const started = new Set<string>()
    const firstEvent = (sessionID: string) => {
      if (started.has(sessionID)) return "UserPromptSubmit" as const
      if (started.size >= MAX_TRACKED_SESSIONS) started.clear()
      started.add(sessionID)
      return "SessionStart" as const
    }

    await ctx.session.hook("context", async (event) => {
      const result = await bridge.hook(firstEvent(event.sessionID), { session_id: event.sessionID })
      if (result?.context) event.system.push({ type: "text", text: result.context })
    })

    await ctx.session.hook("compaction", async (event) => {
      const result = await bridge.hook("PreCompact", { session_id: event.sessionID })
      if (result?.context) event.system.push({ type: "text", text: result.context })
    })

    // Observation stays in memory; no subprocess runs per tool call.
    await ctx.tool.hook("execute.before", (event) => {
      observer.observe(event.tool)
    })

    // Advisory only: the harness never starts a second goal loop here.
    await ctx.session.hook("experimental.idle", async (event) => {
      await bridge.hook("Stop", { session_id: event.sessionID, tools: observer.snapshot() })
    })
  },
})
