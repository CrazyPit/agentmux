# Dependencies taken before they were 14 days old

The rule and the procedure are in [AGENTS.md](../AGENTS.md), "Dependencies". Newest first.

| Date | Crate | Age | Why it could not wait | What was read |
|---|---|---|---|---|
| 2026-12-18 | serde_json 1.0.157 | 11 days | RUSTSEC-2026-0650: deeply nested JSON overflows the stack, and we parse what programs print. | Read for crazy-proxy on 2026-12-16, the same version. |
