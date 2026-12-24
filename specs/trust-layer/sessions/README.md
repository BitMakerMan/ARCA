# Session notes — instructions

These notes are how work survives context loss. Each session gets its own file. Detailed reasoning,
evidence and handoff live here; `../progress.md` stays a short status table and index.

## Naming and creation

- One file per working session: `SESSION-NNN.md`, zero-padded (`SESSION-001.md`, `SESSION-002.md`,
  ...).
- `SESSION-001.md` is pre-created for the first session. For later sessions, copy `TEMPLATE.md`.
- Do not append multiple sessions to one file.
- Add a matching one-line entry to the `../progress.md` session log that links to the file.

## When to write

- Write **continuously**, not just at the end. Record a decision as soon as it is made.
- If context is running low, write the **Handoff for next session** section first.
- Before ending, make sure every section is addressed (use `none` if empty).

## What must be in every note

1. **Handoff for next session** at the top: 3-6 bullets another agent can act on.
2. Objective and which plan tasks were attempted.
3. Files changed (paths) and why.
4. Verification evidence: exact commands and outcomes.
5. Decisions and deviations from the spec, with rationale.
6. Blockers, failures, and things that did not work.
7. Open questions for the following session.
8. Compatibility check (see below).
9. Next unchecked task in `../plan.md`.

## Compatibility check

Every note must record these, with `yes`/`no` and a short reason where relevant:

- Manifest schema 1 or lock schema 1 changed in a breaking way: yes/no (should be no).
- A new protocol feature (tracker, relay, hole punching, v2/hybrid, anonymity, seed server) added:
  yes/no (should be no).
- Untrusted-peer or wide sharing enabled by default or the launch gate weakened: yes/no (should be
  no).
- Private key, secret, peer address, file content or unbounded identifier leaked into logs, metrics,
  status, `.arcalink` or artifacts: yes/no (should be no).
- Verification happened after seeding/downloading/serving/installing instead of before use: yes/no
  (should be no).
- A failed verification was silently re-baselined or deleted the only source: yes/no (should be no).
- A heavy or flaky test was added to the fast PR CI loop: yes/no (should be no).
- An interop or network claim was made without a recorded version/artifact/command: yes/no (should
  be no).
- A finding was left untriaged: yes/no (should be no).
- A fix changed existing protocol/archive/public-plane behavior instead of being additive: yes/no
  (should be no).

## Rules

- Be factual. Do not claim checks or tests passed without running them.
- Link to spec sections instead of duplicating them.
- Never paste secrets, credentials, private key material, real peer addresses or private content.
- If the spec is wrong, record the deviation and update the relevant spec document; do not silently
  diverge.
- Keep the handoff actionable: "next: X in file Y, because Z".
- Do not commit unless the user asks.

## Template

See [TEMPLATE.md](TEMPLATE.md).
