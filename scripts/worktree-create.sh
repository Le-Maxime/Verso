#!/usr/bin/env bash
# Makes a worktree that can build and follow plans like the main checkout.
# Claude Code runs it as its WorktreeCreate hook (.claude/settings.json); other
# agents run it by hand: scripts/worktree-create.sh <name>
#
# Takes the name as its argument, or else reads {"name": ...} on stdin (the
# hook's form), and prints the new worktree's path on stdout
# (everything else goes to stderr). The worktree goes to
# .claude/worktrees/<name> on branch worktree-<name>, from the main checkout's
# HEAD (local commits included). Then:
#   - notes/ and testbooks/ are symlinks to the main checkout's, so plans,
#     skills and `git -C notes` commits are shared, not forked;
#   - .claude/skills and .agents/ (where other agents find the skills) link
#     to notes/skills and the main checkout's .agents/, as there;
#   - each submodule the main checkout has checked out (nested ones too) is
#     cloned from the main checkout's copy, with no network, then pointed back
#     at its upstream URL.
# The C/C++ libraries aren't rebuilt per worktree when VERSO_NATIVE_CACHE is
# set (in ~/.cargo/config.toml on the maintainer's machine).
set -euo pipefail

if [ $# -gt 0 ]; then name=$1; else name=$(jq -er .name); fi
case $name in
    ''|.*|*/*|*[!A-Za-z0-9._-]*) echo "worktree-create: bad name '$name'" >&2; exit 1 ;;
esac

here=$(cd "$(dirname "$0")" && pwd)
main=$(cd "$(git -C "$here" rev-parse --path-format=absolute --git-common-dir)/.." && pwd)
dir=$main/.claude/worktrees/$name
branch=worktree-$name

if [ -e "$dir/.git" ]; then
    echo "$dir"
    exit 0
fi

if git -C "$main" show-ref --verify --quiet "refs/heads/$branch"; then
    git -C "$main" worktree add "$dir" "$branch" >&2
else
    git -C "$main" worktree add -b "$branch" "$dir" HEAD >&2
fi

for link in notes testbooks; do
    [ -e "$main/$link" ] && ln -sfn "$main/$link" "$dir/$link"
done
if [ -d "$main/notes/skills" ]; then
    mkdir -p "$dir/.claude"
    ln -sfn ../notes/skills "$dir/.claude/skills"
fi
[ -d "$main/.agents" ] && ln -sfn "$main/.agents" "$dir/.agents"

# Clones each submodule of $2 that is checked out in $1 from $1's copy.
clone_submodules() {
    local src=$1 dst=$2 key path sub url
    [ -f "$dst/.gitmodules" ] || return 0
    while read -r key path; do
        sub=${key#submodule.}
        sub=${sub%.path}
        [ -e "$src/$path/.git" ] || continue
        url=$(git -C "$src/$path" remote get-url origin)
        git -C "$dst" submodule init -- "$path" >/dev/null
        if ! git -C "$dst" -c protocol.file.allow=always -c "submodule.$sub.url=$src/$path" \
            submodule update --quiet -- "$path" >&2; then
            echo "worktree-create: local clone of $path failed; fetching it" >&2
            git -C "$dst" submodule update --quiet --depth 1 -- "$path" >&2
        fi
        git -C "$dst/$path" remote set-url origin "$url"
        clone_submodules "$src/$path" "$dst/$path"
    done < <(git config -f "$dst/.gitmodules" --get-regexp '^submodule\..*\.path$')
}
clone_submodules "$main" "$dir"

echo "$dir"
