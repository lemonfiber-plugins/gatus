# Gatus for lemonfiber

**Watches the things the stack depends on and tells you which one went, rather than
that something did.** This plugin adds [Gatus](https://github.com/TwiN/gatus) as the
stack's outside watcher, in Uptime Kuma's stead. The bundle neither ships nor offers it:
you install it from this repository.

## How lemonfiber carries it

This repository holds Gatus's manifest and the adapter that speaks lemonfiber's
`status.watch` contract in front of it: a Rust crate built on the core's adapter kit,
into the image `ghcr.io/lemonfiber-plugins/gatus`, published from every commit on
`main` and from each tag the release train cuts.

Gatus reads every file of its configuration directory and reads them again within
thirty seconds of one changing. `config.yaml` is yours; `lemonfiber.yaml` beside it is
the adapter's, written whole from the monitors lemonfiber provisions, each in the group
`lemonfiber` and named by its tag. A provision answers once Gatus has read the
monitor, asking every two seconds for up to 35. A job checks in at the external
endpoint its heartbeat was given, with the token the adapter drew for it. What each
monitor found is read from Gatus's own API.

`config.yaml` turns Gatus's metrics on, and lemonfiber keeps what they say to draw each
monitor over time. Each series carries the monitor's name and group, so the names of
monitors you add yourself are kept with them.

## What is here

| Path | What it is |
| --- | --- |
| `plugin.toml` | The plugin's manifest |
| `Cargo.toml`, `src/` | The adapter, built on `lemonfiber-adapter-kit` |
| `Dockerfile` | The adapter's image |
| `config/gatus/` | The configuration Gatus starts with, written into its configuration directory |
| `recordings/` | What the pinned Gatus answered each proof |
| `targets.toml` | The lemonfiber its checks run against, and the core the adapter is built on |
| `proofs.json` | What those checks said, committed |
| `status.toml` | The requirements this repository holds |

## Checks

The plugin verdict is one job of spec's
[`first-party-plugin`](https://github.com/lemonfiber/spec/blob/main/.github/workflows/first-party-plugin.yml)
workflow: the manifest as the lemonfiber `targets.toml` names reads it, every proof
against its recording, and every pinned digest. `rust.yml` holds the adapter to its
format, lints, tests, every line covered and its dependency policy. This repository
holds no Python of its own. `just ci` runs the gates that need nothing but this tree.

## Licence

The adapter and the data in this repository are under the licence in `LICENSE`. Gatus
itself is under the Apache License 2.0 and is not distributed here: this repository
names an image, it does not contain one.
