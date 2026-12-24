# AGENTS.md

Seadive's canonical engineering and automated-contributor instructions live in [`AGENT.md`](AGENT.md) (kept intact for backward compatibility).

Read in order before modifying the codebase:

1. [`PLAN.md`](PLAN.md) — milestones, decisions, and session handover history
2. [`AGENT.md`](AGENT.md) — engineering, Rust, Win32/COM, safety, testing, and verification rules
3. [`SPEC.md`](SPEC.md) — authoritative technical specification
4. [`PRODUCT.md`](PRODUCT.md) — current shipped capabilities and numbered invariants
5. [`SECURITY.md`](SECURITY.md) — outbound data matrix, storage layout, and OWASP Agentic threat model
6. [`DESIGN.md`](DESIGN.md) — GUI design tokens, WCAG contrast guarantees, and automated token checks (for any `seadive-gui` change)

Verify changes before finishing:

```powershell
.\scripts\check.ps1
.\scripts\test.ps1
```
