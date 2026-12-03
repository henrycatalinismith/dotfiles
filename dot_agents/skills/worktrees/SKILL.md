---
name: worktrees
description: >
  Use BEFORE creating or removing a git worktree in any repo, whether the user
  asks ("create a worktree to work on this", "clean up that worktree") or you
  need an isolated checkout for parallel work. All worktrees must live in
  ~/worktree and are created and removed with the `worktree` command.
---

# Creating git worktrees

Always create worktrees with the `worktree` command (`~/.local/bin/worktree`).
Never use `git worktree add` directly, and never use OpenCode's
`worktree_create` tool (it puts worktrees in the wrong place).

```sh
worktree <branch> [--repo <path>] [--base <ref>] [--prompt-file <file>]
```

It creates `~/worktree/<repo>-<branch with / as ->` and, inside Rex, opens a
new tab in the current Rex session: opencode on the left, lazygit on the right.
With `--prompt-file`, the new opencode starts working on that prompt
immediately. Without it, opencode sits idle.

## Branch name

Use the name the user gave, if any. Otherwise follow the repo's existing
convention: check recent branches with
`git branch -a --sort=-committerdate | head -20` and copy their style
(prefixes, separators, ticket IDs, etc.). If there's no clear pattern, use a
short kebab-case description.

## Base branch

Default: omit `--base`; the command branches from the repo's default branch.
Pass `--base` only when the context makes another base obvious, e.g. the work
builds on a long-lived branch the conversation has been on. If it's genuinely
unclear which base is wanted (e.g. you're on a feature branch with relevant
uncommitted or unpushed work), ask the user before creating the worktree.

## Handing off the current task

When the user wants to move the work discussed in this session into a
worktree, the new opencode session starts with no memory of this one. Write a
handoff prompt so it can carry on without asking anything:

1. Write the prompt to a temp file (not inside the repo or worktree). Include:
   - The goal, in one or two sentences.
   - Decisions and requirements already agreed, with the user's constraints
     verbatim (e.g. "don't touch anything else", "no new dependencies").
   - Relevant files, functions and findings, so it doesn't redo investigation.
   - What's done and what's left. Say the worktree starts from the base branch,
     so uncommitted changes here are NOT in it (copy them over first if needed).
   - The next concrete step, and to start on it now.
   Write it as a direct instruction to the new agent, not a chat transcript.
2. Run `worktree <branch> --prompt-file <file>` from the repo.
3. Stop working on that task here. Tell the user the worktree path, the branch,
   and that a new Rex tab has opened where opencode has already started.

If the user just wants an empty worktree, run `worktree <branch>` with no
prompt file.

## Outside Rex

If the command says it is not in Rex, it only creates the worktree. Tell the
user the path. Don't try to open tabs yourself.

## Removing

Run `worktree rm <branch>` from the repo (or pass `--repo <path>`). It removes
the worktree, deletes the branch if it's merged (squash merges included) and
closes its Rex tab. Don't do these steps by hand, and never `rm -rf` a worktree.

If it refuses because of uncommitted changes, show the user what's uncommitted
and ask before doing anything else.
