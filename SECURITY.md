# Security policy

## Supported versions

The project is pre-release. Only the latest commit on `main` and the latest release get
fixes.

## Reporting a vulnerability

Please do not open a public issue. Report it privately through
[GitHub's private vulnerability reporting](https://github.com/josep-audenis/f1-cli/security/advisories/new).

Include the version (`f1 --version`), your platform and the steps to reproduce. You
should get a reply within a week.

## Scope

`f1` runs locally and talks only to public data providers over HTTPS. Issues of interest
include: unsafe handling of provider responses or cached files, path traversal through
`F1_CACHE_DIR` or selectors, credentials or tokens leaking into logs, and anything
reachable through `f1 mcp serve`.
