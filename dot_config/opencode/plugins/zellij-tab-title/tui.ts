import { execFile } from "node:child_process"
import { Plugin } from "@opencode/plugin/tui"

// Names this pane's Zellij tab after the session shown, or "opencode" on the home screen.

const MAX = 30

const zellij = (args: string[]) =>
  new Promise<string>((resolve, reject) =>
    execFile("zellij", args, (error, stdout) => (error ? reject(error) : resolve(stdout))),
  )

const shorten = (title: string) => (title.length > MAX ? `${title.slice(0, MAX - 1)}…` : title)

export default Plugin.define({
  id: "dotfiles.zellij-tab-title",
  setup(context) {
    const paneID = Number(process.env.ZELLIJ_PANE_ID)
    if (!process.env.ZELLIJ || Number.isNaN(paneID)) return

    const title = () => {
      const route = context.ui.router.current()
      if (route.type !== "session") return "opencode"
      return shorten(context.data.session.get(route.sessionID)?.title || "opencode")
    }

    let named: string | undefined
    const rename = async () => {
      const name = title()
      if (name === named) return
      named = name
      try {
        // Looked up each time, since the pane can be moved to another tab.
        const panes = JSON.parse(await zellij(["action", "list-panes", "--json"]))
        const pane = panes.find((p: any) => p.id === paneID && !p.is_plugin)
        if (pane) await zellij(["action", "rename-tab-by-id", String(pane.tab_id), name])
      } catch {
        named = undefined
      }
    }

    rename()
    const stop = context.data.listen(() => void rename())
    // Route changes don't always come with an event.
    const timer = setInterval(() => void rename(), 2000)
    return () => {
      stop()
      clearInterval(timer)
    }
  },
})
