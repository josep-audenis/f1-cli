# Fixture data notice

The files under `v1/` are responses recorded from public F1 data providers. They are
wrapped in this project's cache format (`{url, fetched_at, body}`):

- `v1/jolpica/`: the [Jolpica F1 API](https://github.com/jolpica/jolpica-f1), per its
  [terms](https://github.com/jolpica/jolpica-f1/blob/main/TERMS.md).
- `v1/openf1/`: [OpenF1](https://openf1.org).

Both datasets are © their providers and licensed under
[CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/). They are **not**
covered by the project's MIT licence.

It is included unmodified, for non-commercial software testing only.

To re-record a fixture, run the CLI online with this directory as the cache:

```sh
F1_CACHE_DIR=fixtures F1_NOW=2026-12-14T12:00:00Z f1 --refresh results monaco -s 2010
```
