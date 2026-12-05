#!/usr/bin/env bash
# Removes a worktree made by worktree-create.sh. Claude Code runs it as its
# WorktreeRemove hook (.claude/settings.json); other agents run it by hand. Reads {"worktree_path": ...} on stdin. Refuses a
# worktree with uncommitted changes, including inside submodules; otherwise
# removes it (its notes/ and testbooks/ symlinks are unlinked, never followed)
# and deletes its worktree-<name> branch if that is merged.
set -euo pipefail

wt=$(jq -er .worktree_path)
[ -e "$wt" ] || exit 0

main=$(cd "$(git -C "$wt" rev-parse --path-format=absolute --git-common-dir)/.." && pwd)
if [ "$(cd "$wt" && pwd)" = "$main" ]; then
    echo "worktree-remove: refusing to remove the main checkout" >&2
    exit 1
fi

changes=$(git -C "$wt" status --porcelain --ignore-submodules=none)
if [ -n "$changes" ]; then
    echo "worktree-remove: $wt has uncommitted changes; keeping it:" >&2
    echo "$changes" >&2
    exit 1
fi

branch=$(git -C "$wt" symbolic-ref --quiet --short HEAD || true)
# --force: git refuses to remove a worktree with submodules otherwise; the
# status check above already showed nothing would be lost.
git -C "$main" worktree remove --force "$wt" >&2
case $branch in
    worktree-*) git -C "$main" branch -d "$branch" >&2 2>/dev/null || true ;;
esac
