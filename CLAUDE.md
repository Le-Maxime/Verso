@AGENTS.md

# Claude Code

Only what is specific to Claude Code or Claude models goes here; everything
else belongs in AGENTS.md.

- **Searches across many files** (where is X used, how do the screens do Y) go to
  the read-only `Explore` subagent on Sonnet (`model: "sonnet"`), not a
  `general-purpose` one, so its file dumps stay out of your context.
- **Worktrees** come from `claude --worktree` or a subagent's
  `isolation: "worktree"`: the `WorktreeCreate` and `WorktreeRemove` hooks in
  `.claude/settings.json` run `scripts/worktree-create.sh` and
  `worktree-remove.sh`, so don't run them yourself.
