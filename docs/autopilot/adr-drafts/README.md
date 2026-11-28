# Autopilot architecture: ADR drafts

Drafts from the Autopilot wayfinder (issue #2095), proposed on 2026-11-27. They take effect with the Autopilot spec in `docs/mvp-spec.md`.

A draft is not an ADR yet, so it stays out of `docs/adr/`. The Story that builds a draft numbers it into `docs/adr/`, together with the tests it names under "Enforced by". `scripts/adr/check-adr-enforcers.mjs` refuses an ADR whose enforcer does not exist, so a draft cannot be numbered before its tests.

| Draft | Decides |
|---|---|
| [2](2-a-story-launches-from-the-core-attended-or-unattended.md) | A Story launches from the core through one interface, attended or unattended |

Order of building: 2 first, because it changes no behaviour. Drafts 7, 1, 5, 6, 4 and 3 are built: they are ADR 45, ADR 46, ADR 47, ADR 48, ADR 50 and ADR 51.
