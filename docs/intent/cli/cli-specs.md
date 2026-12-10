---
prefix: CLI
---

# cli specs

**LLD**: docs/intent/cli/cli-design.md

- [x] **CLI-001**: The lidc check command shall exit 0 when there are no findings, 1 on a finding at or above --fail-on, and 2 on an unknown check ID.
- [x] **CLI-002**: The lidc --json check output shall give every located finding its path and line.
- [x] **CLI-010**: While --json is given, the system shall report errors as JSON.
- [x] **CLI-011**: While --json is given, the lidc init command shall report what it created as JSON.
- [ ] **CLI-012**: The system shall offer a specs query command, filtered by prefix and status, that reports each spec's file and line.
