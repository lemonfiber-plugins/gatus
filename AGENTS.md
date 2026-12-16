# AGENTS.md — lemonfiber-plugins/gatus

> **Start at the roadmap and board on [lemonfiber.app](https://lemonfiber.app),
> rendered from the report of where every unreleased version stands. Then the
> rules** every repository shares:
> [working in the repositories](https://github.com/lemonfiber/spec/blob/main/50-governance/working-in-the-repositories.md)
> and [the rules for agents](https://github.com/lemonfiber/spec/blob/main/50-governance/ai-contributors.md).
> This file holds only what is true of this repository.

## What this repo is

Gatus as a first-party lemonfiber plugin, the substitute that proves `status.watch`
in Uptime Kuma's stead: `plugin.toml` and the adapter that speaks the `status.watch@1`
contract in front of Gatus. The adapter is the Rust crate at the root, built on
`lemonfiber-adapter-kit` from the core at the commit `Cargo.toml` pins, into the image
the `Dockerfile` builds. `release.yml` publishes that image from every commit on `main`
and from the train's tag.

## The rules you cannot break

- **The plugin id is the service's id** (`ARCH-R266`).
- **Only `lemonfiber.yaml` is the adapter's.** Gatus reads every file of its
  configuration directory; every other file there is the operator's and is read, never
  written. `lemonfiber.yaml` is written whole, owner-only, from what lemonfiber
  provisioned, which the adapter keeps owner-only in its own configuration directory.
- **A monitor is lemonfiber's only where lemonfiber provisioned its tag.** Each is in
  the group `lemonfiber` and named by its tag, so its key is the one Gatus makes of
  those two.
- **No `$` reaches Gatus unescaped.** Gatus expands environment variables in its
  configuration, so every `$` is written `$$`.
- **Gatus reads its configuration again within thirty-one seconds of a change** and
  checks every monitor at once (`concurrency` in `config.yaml`), each within the
  `client.timeout` the adapter tells it. Gatus counts a file as changed only when it was
  written in a later whole second than its last read, so the adapter marks the file it
  writes two seconds ahead. A provision answers once Gatus has checked
  the monitor, inside the contract's deadline, and a check-in to a heartbeat Gatus has
  not read yet is refused saying so.
- **A container or a word in an answer is never a monitor here**: Gatus checks
  addresses, hosts and names, and a provision names no word.
- **Its starting files are under `config/gatus/`** (`ARCH-R271`). Gatus starts only
  from a configuration naming a monitor, so `config.yaml` names one watching Gatus
  itself.
- **Every service declares `reaches` and `asks_for`** (`ARCH-R270`).
- **No Python here.** The reader is spec's `first-party-plugin` workflow's.
- **No `unwrap`, `expect`, `panic` or indexing** outside tests. The lints in
  `Cargo.toml` are the core's.
- **The core's crates move with the train.** The `rev` in `Cargo.toml` is the core
  commit `targets.toml` names, the same for every `lemonfiber-*` crate.
- **Moving Gatus's digest** means recording every response again against the new
  image.
