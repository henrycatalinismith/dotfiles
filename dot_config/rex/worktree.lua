local home = os.getenv("HOME")
local terminal = "com.superlogical.terminal"

local path = table.concat({
  home .. "/.local/bin",
  "/opt/homebrew/bin",
  home .. "/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS",
  os.getenv("PATH") or "/usr/bin:/bin",
}, ":")

rex.action{
  name     = "new_worktree",
  title    = "New Worktree…",
  category = "Git",
  keywords = "git branch worktree opencode lazygit",
  args     = { name = "string?", dir = "string?" },
  run      = function(ctx, args)
    local dir = args.dir
    if dir == nil then
      local r, err = rex.block.call(terminal, "pwd", { block_id = ctx.block_id })
      if err ~= nil or r == nil or not r.pwd then
        error("New Worktree: can't tell which folder the focused pane is in", 0)
      end
      dir = r.pwd:gsub("^file://[^/]*", ""):gsub("%%(%x%x)", function(h) return string.char(tonumber(h, 16)) end)
    end

    local check = rex.exec({ "git", "-C", dir, "rev-parse", "--git-dir" }, { env = { PATH = path } })
    if not check.ok then
      error("New Worktree: " .. dir .. " is not in a git repo", 0)
    end

    local name = args.name or rex.ui.input{ title = "New worktree", placeholder = "Branch name", confirm = "Create worktree" }
    if name == nil then return end
    name = name:match("^%s*(.-)%s*$")
    if name == "" then return end

    local r, err = rex.exec(
      { home .. "/.local/bin/worktree", name, "--repo", dir, "--session", ctx.session_id },
      { cwd = dir, env = { PATH = path, REX_SESSION = false, REX_BLOCK = false } }
    )
    if r == nil then error("New Worktree: " .. tostring(err), 0) end
    if not r.ok then
      error("New Worktree: " .. (r.stderr ~= "" and r.stderr or r.stdout), 0)
    end
    rex.log("info", r.stdout)
  end,
}
