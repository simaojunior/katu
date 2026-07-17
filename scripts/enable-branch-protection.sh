#!/usr/bin/env bash
#
# Enable server-side protection on `main` via a GitHub ruleset.
#
# Branch protection / rulesets are free ONLY on public repos (and on paid
# plans for private ones), so run this the day katu goes public. Until then,
# the local lefthook hooks (lefthook.yml) are the only guard, and outside
# contributors are already gated because they can't push to your repo —
# they fork and open PRs.
#
# The ruleset it creates:
#   - blocks direct pushes to main (a PR is required)
#   - requires the CI `check` job to be green before merge
#   - blocks branch deletion and force-pushes
#   - requires 0 approvals, so you can still self-merge your own PRs solo
#
# Usage:  ./scripts/enable-branch-protection.sh [owner/repo]
# Needs:  gh (authenticated) — https://cli.github.com
set -euo pipefail

REPO="${1:-$(gh repo view --json nameWithOwner -q .nameWithOwner)}"

if [ "$(gh repo view "$REPO" --json visibility -q .visibility)" != "PUBLIC" ]; then
  echo "note: $REPO is not public yet — GitHub rulesets on a free plan need a public repo." >&2
  echo "      Make it public first (Settings → General → Danger Zone), then re-run." >&2
  exit 1
fi

gh api --method POST "repos/$REPO/rulesets" --input - <<'JSON'
{
  "name": "protect-main",
  "target": "branch",
  "enforcement": "active",
  "conditions": {
    "ref_name": { "include": ["~DEFAULT_BRANCH"], "exclude": [] }
  },
  "rules": [
    { "type": "deletion" },
    { "type": "non_fast_forward" },
    {
      "type": "pull_request",
      "parameters": {
        "required_approving_review_count": 0,
        "dismiss_stale_reviews_on_push": false,
        "require_code_owner_review": false,
        "require_last_push_approval": false,
        "required_review_thread_resolution": false
      }
    },
    {
      "type": "required_status_checks",
      "parameters": {
        "strict_required_status_checks_policy": true,
        "required_status_checks": [ { "context": "check" } ]
      }
    }
  ]
}
JSON

echo "✓ Ruleset 'protect-main' created for $REPO."
