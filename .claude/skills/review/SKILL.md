---
name: review
description: "[Katu] Multi-agent code review. Spawns parallel security, performance, and quality reviewers for the katu terminal multiplexer, then a red team auditor, then presents findings for the user to judge. Accepts a prompt, GitHub issue URL, PRD file, or no args. Use when: review, code review, review this, check my changes, security review, quality check."
---

# Review

Multi-agent code review pipeline with three parallel specialized reviewers, red team audit, and user judgment. Rust-specialized for the katu terminal multiplexer (client/server over a unix socket, hand-rolled crossterm TUIs, PTY management).

## Usage

- `/review` - asks what to review
- `/review <prompt>` - review current changes against the prompt
- `/review <url>` - review against a GitHub issue/PR
- `/review <path>` - review against a PRD/spec file

## Workflow

### Phase 1: Understand the review target

**No arguments:** Ask: "What should I review? Describe it, paste an issue URL, or point me to a spec file."

**Prompt:** Use directly as review context.

**URL:** Fetch:
- `gh issue view <number> --json title,body --jq '.title + "\n\n" + .body'`
- `gh pr view <number> --json title,body --jq '.title + "\n\n" + .body'`

**File path:** Read it.

Store as `{review_context}`.

### Phase 2: Get the diff

```bash
git diff main...HEAD
git diff main...HEAD --stat
```

If empty, try `git diff HEAD~1`. If still empty, tell the user there's nothing to review and stop.

Store as `{diff}` and `{diff_stat}`.

### Phase 3: Scout

Launch an `Explore` agent:

> Map the katu areas touched by these changed files. Return: architecture (client/server boundary, katu-core purity — no HTTP or UI deps), patterns, conventions, test structure (inline `#[cfg(test)]`, ANSI-buffer assertions), error handling (thiserror enums), project rules from `.claude/rules/*.md` and PRD.md.
>
> Changed files:
> {diff_stat}

Store as `{scout_context}`.

### Phase 4: Parallel review

Launch **3 agents in parallel** (single message, 3 Agent tool calls), each a general-purpose agent with a specialized brief:

- **security**: "Review this diff for security issues. katu-specific surface: file permissions (dirs 0700, files 0600 per PRD §5.3 — session state, HTTP history/collections may hold auth headers), secrets written to disk or logs, unix socket exposure, command/arg injection into spawned PTY processes, path traversal in config/collection discovery.\n\n## Review Context\n{review_context}\n\n## Codebase Context\n{scout_context}\n\n## Diff\n{diff}"
- **performance**: "Review this diff for performance issues. katu-specific surface: render loop allocations (the status line and TUIs rebuild ANSI buffers per frame), attach latency (< 50ms budget), server idle footprint, blocking calls on the event loop (crossterm `event::read` vs `poll`), unbounded buffers/scrollback, thread spawns per keystroke.\n\n## Review Context\n{review_context}\n\n## Codebase Context\n{scout_context}\n\n## Diff\n{diff}"
- **quality**: "Review this diff for quality issues (design, testing, Rust idioms, minimalism). Enforce .claude/rules/rust.md: no unwrap in production code, no wildcard `_ =>` on own enums, no `.clone()` to appease the borrow checker, modules <300 lines for new code, boolean params → enums, tests alongside code, katu-core stays dependency-light.\n\n## Review Context\n{review_context}\n\n## Codebase Context\n{scout_context}\n\n## Diff\n{diff}"

**CRITICAL**: All 3 in the **same message** so they run concurrently.

Store as `{security_report}`, `{performance_report}`, `{quality_report}`.

### Phase 5: Establish the main review

Synthesize the three reports (you, not a subagent):

1. Merge findings into unified tiers (Critical / High / Medium / Low / Positive)
2. Deduplicate same `file:line` across reviewers
3. Tag each finding: `[security]`, `[performance]`, `[quality]`
4. Present the **main review** to the user before the red team audit

```markdown
## Code Review: {branch name}

**Diff:** {files changed}, {insertions}+, {deletions}-
**Reviewers:** security, performance, quality

### Critical
- [{source}] **{title}** at `{file}:{line}`
  {description}
  **Test (RED first):** {failing test}
  **Fix:** {minimal fix}

### High / ### Medium / ### Low
- ...

### Good patterns
- ...
```

### Phase 6: Red team audit

Once the main review is established, launch a fresh agent to stress-test it:

> Audit these three code review reports against the actual katu codebase and project rules (.claude/rules/*.md, PRD.md). Verify findings against actual code, check for false positives, blind spots, contradictions, severity miscalibration.
>
> ## Review Context
> {review_context}
>
> ## Security Review
> {security_report}
>
> ## Performance Review
> {performance_report}
>
> ## Quality Review
> {quality_report}

Store as `{audit_report}`.

### Phase 7: Apply the audit

Refine the main review with the auditor's output:

1. Drop findings flagged as false positives
2. Apply severity adjustments
3. Mark high-confidence findings verified
4. Add blind spots as new findings
5. Re-deduplicate

Present the **audit-adjusted review**:

```markdown
## Code Review: {branch name} (audit-adjusted)

**Diff:** {files changed}, {insertions}+, {deletions}-
**Reviewers:** security, performance, quality + red team audit

### Critical
- [{source}] **{title}** at `{file}:{line}`
  {description}
  **Test (RED first):** {failing test}
  **Fix:** {minimal fix}

### High / ### Medium / ### Low
- ...

### Good patterns
- ...

### Audit notes
- {false positives removed and why}
- {severity adjustments made}
- {blind spots added}

**Verdict:** {Critical/High -> "Needs fixes" | Medium/Low only -> "Clean with suggestions" | Nothing -> "Ship it"}
```

### Phase 8: User choice

If verdict is **not** "Ship it":

> **What next?**
>
> **a)** Write full report to `docs/reviews/{branch-name}.md`
> **b)** Address findings (TDD, RED first, baby steps)

**Wait for the user to choose.**

**Option a:** Write the report file.

**Option b:** Prioritized fix list (critical → high → medium). One at a time. Every fix starts with a failing test. Run `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` after each fix.

If **"Ship it"**: congratulate and stop.

## Principles

- TDD strictly. Every fix starts with RED first
- Baby steps. One fix at a time
- Rust-aware. Reviewers specialize on katu concerns: PTY lifecycle, raw-mode/alt-screen guards, ANSI rendering, unix-socket protocol, file permissions
- Project-aware. Reviewers and auditor check `PRD.md` and `.claude/rules/*.md`
- Adversarial audit. Red team kills bad findings and finds blind spots, it doesn't add noise

## Pipeline

```
/po -> GitHub issue -> /dev -> /review -> commit -> /pr
```
