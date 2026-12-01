#!/bin/bash
# PreToolUse hook for Bash: no commits or pushes to main or develop. Changes reach them through
# pull requests (gh pr merge); scripts/testflight makes the one direct commit, the build bump.
input=$(cat)
cmd=$(jq -r '.tool_input.command // ""' <<<"$input")
cwd=$(jq -r '.cwd // "."' <<<"$input")
grep -qE '(^|[;&|(]|\s)git(\s+-C\s+\S+)?\s+(commit|push)\b' <<<"$cmd" || exit 0

# The branch where the command runs: a leading "cd dir" or "git -C dir" moves it.
dir=$cwd
d=$(sed -nE 's/^[[:space:]]*cd[[:space:]]+("[^"]+"|[^ ;&]+).*/\1/p' <<<"$cmd" | tr -d '"'); [[ -n $d ]] && dir=$d
d=$(sed -nE 's/.*git[[:space:]]+-C[[:space:]]+("[^"]+"|[^ ;&]+).*/\1/p' <<<"$cmd" | tr -d '"'); [[ -n $d ]] && dir=$d
[[ $dir = /* ]] || dir=$cwd/$dir
branch=$(git -C "$dir" branch --show-current 2>/dev/null)

if grep -qE 'git(\s+-C\s+\S+)?\s+commit\b' <<<"$cmd" && [[ $branch == main || $branch == develop ]]; then
  echo "Blocked: no commits on $branch. Make a branch (or a worktree) and open a pull request; see AGENTS.md." >&2
  exit 2
fi
# Only the push command itself, up to the next ; & | or line end, not text around it.
push=$(grep -oE 'git([[:space:]]+-C[[:space:]]+[^[:space:]]+)?[[:space:]]+push([^;&|]*)' <<<"$cmd" | head -1)
if [[ -n $push ]]; then
  # "main" or "develop" as the target, or a bare push (or of HEAD) from one of them
  if grep -qE '(\s|:|\+)(refs/heads/)?(main|develop)(\s|$)' <<<"$push" \
    || grep -qE '\s--(all|mirror)(\s|$)' <<<"$push" \
    || { [[ $branch == main || $branch == develop ]] && { ! grep -qE 'push(\s+-\S+)*\s+\S+\s+\S' <<<"$push" || grep -qE 'push.*\sHEAD(\s|$)' <<<"$push"; }; }; then
    echo "Blocked: no pushes to main or develop. Push your branch and merge it through a pull request (gh pr merge)." >&2
    exit 2
  fi
fi
exit 0
