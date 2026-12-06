import { appendFileSync, writeFileSync } from "node:fs"
const DEBUG = "/private/var/folders/gm/gkxngx7563n7s9r1h0_b1bwh0000gn/T/opencode/zellij-status.log"
const log = (m: string) => { try { appendFileSync(DEBUG, `${new Date().toISOString()} ${process.pid} ${m}\n`) } catch {} }
import { Plugin } from "@opencode/plugin/tui"

// Reports the shown session's state to Zellij's inbox with OSC 7501. OpenCode itself
// reports working, blocked and idle but never done or failed, and its idle can land
// just after ours, so finishing states are sent again shortly after.

type State = "working" | "done" | "blocked" | "error" | "idle"

const b64 = (text: string) => Buffer.from(text.slice(0, 200)).toString("base64")

const send = (state: State, extra: Record<string, string> = {}) => {
  log(`send ${state} zellij=${process.env.ZELLIJ}`)
  if (!process.env.ZELLIJ) return
  const fields = Object.entries({ state, app: "opencode", ...extra }).map(([k, v]) => `${k}=${v}`)
  try {
    writeFileSync("/dev/tty", `\x1b]7501;${fields.join(":")}\x1b\\`)
  } catch (e) { log(`tty error ${e}`) }
}

export default Plugin.define({
  id: "dotfiles.zellij-status",
  setup(context) {
    log("setup")
    context.data.listen(({ details }: any) => log(`event ${details?.type}`))
    // tui.session.select doesn't fire for a session started from the home screen, so
    // look at the route each time. Subagents' own sessions are ignored.
    const shownSession = () => {
      const route = context.ui.router.current()
      return route.type === "session" ? route.sessionID : undefined
    }
    let shown = shownSession()
    let finished = false
    let timer: ReturnType<typeof setTimeout> | undefined

    const report = (state: State, extra: Record<string, string> = {}) => {
      clearTimeout(timer)
      send(state, extra)
      if (state === "done" || state === "error") timer = setTimeout(() => send(state, extra), 500)
    }
    const running = (id: string) => context.data.session.status(id) === "running"
    const mine = (id: string) => {
      shown = shownSession() ?? shown
      return id === shown
    }

    const stops = [
      context.data.on("tui.session.select", (e) => {
        shown = e.data.sessionID
        finished = false
        report(running(e.data.sessionID) ? "working" : "idle")
      }),
      context.data.on("session.execution.started", (e) => {
        if (!mine(e.data.sessionID)) return
        finished = false
        report("working")
      }),
      context.data.on("session.execution.succeeded", (e) => {
        if (!mine(e.data.sessionID)) return
        finished = true
        report("done")
      }),
      context.data.on("session.idle", (e) => {
        if (!mine(e.data.sessionID) || finished) return
        finished = true
        report("done")
      }),
      context.data.on("session.execution.failed", (e) => {
        if (!mine(e.data.sessionID)) return
        finished = true
        report("error", { msg: b64(e.data.error?.message ?? "OpenCode error") })
      }),
      context.data.on("session.execution.interrupted", (e) => {
        if (!mine(e.data.sessionID)) return
        finished = true
        report("idle")
      }),
      context.data.on("permission.asked", (e) => {
        if (!mine(e.data.sessionID)) return
        report("blocked", { kind: "permission", msg: b64(`Permission: ${e.data.action}`) })
      }),
      context.data.on("form.created", (e) => {
        if (!mine(e.data.form.sessionID)) return
        report("blocked", { kind: "question", msg: b64(e.data.form.title || "Question") })
      }),
      ...(["permission.replied", "form.replied", "form.cancelled"] as const).map((name) =>
        context.data.on(name, (e: any) => {
          if (!mine(e.data.sessionID)) return
          report(running(e.data.sessionID) ? "working" : "idle")
        }),
      ),
    ]

    if (shown) report(running(shown) ? "working" : "idle")

    return () => {
      clearTimeout(timer)
      stops.forEach((stop) => stop())
    }
  },
})
