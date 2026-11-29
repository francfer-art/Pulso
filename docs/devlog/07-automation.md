# 07 · Automation: a website that updates itself

## What was built

Pulso now runs on its own. Every weekday at 22:30 UTC, after the US market close, GitHub starts a
virtual machine, compiles the Rust program, downloads the day's prices, recomputes every metric,
rebuilds the website, saves the new data to the repository and publishes the site. Nobody has to press
anything. Every change to the code is also checked automatically (formatting, lints, 129 tests) before
it can break the site. Hosting is free: GitHub Pages, optionally behind Cloudflare.

## The key idea

**Two workflows, minimal permissions.**

```yaml
on:
  schedule:
    - cron: "30 22 * * 1-5"     # weekdays after the US close
  workflow_dispatch:            # a button to run it by hand
  push:
    branches: [main]            # code changes: rebuild only, no download
```

- The build job may write to the repository (to commit `data/`), and nothing else.
- The deploy job may publish to Pages, and nothing else.
- Only the `public/` folder is published, so source code and data never become part of the website.
- A Cloudflare cache purge is ready, but it only runs once the API token exists as a GitHub secret.
  Tokens never live in the repository.

## What I learned about Rust, coming from C

1. **Reproducible builds for free.** `Cargo.lock` pins every dependency version, so the GitHub machine
   compiles exactly what I compiled. In C this needs vendoring or a package manager and some discipline.
2. **`cargo clippy -- -D warnings` as a gate.** Treating every lint as an error in CI keeps the
   codebase consistently idiomatic, like `-Wall -Werror` but with hundreds of Rust-specific checks.
3. **Separating "update" (network) from "build" (pure).** Code pushes rebuild from the committed data
   without touching the network, so a deploy can never fail because Yahoo is down.

## Something visual

The Actions tab: a green "Deploy site" run every weekday, followed by a commit from
`github-actions[bot]`: "Update market data (2026-11-30)". Screenshot: TODO after the first scheduled run.

## LinkedIn post draft

> My website updates itself every evening at 22:30 UTC, and it costs €0.
>
> Phase 7 of Pulso, my first Rust project: automation. Every weekday, after the US close, a GitHub
> Actions machine:
> 1. compiles the Rust program,
> 2. downloads the day's prices,
> 3. recomputes every metric, the regime and the summary,
> 4. commits the new data to the repository,
> 5. publishes the site on GitHub Pages.
>
> Choices I'd make again:
> • Least privilege: the job that commits data can't publish, and the one that publishes can't commit.
> • "Download" and "build" are separate commands. A code change rebuilds from stored data, so a
>   provider outage never blocks a deploy.
> • 129 tests, formatting and lints run on every push before anything goes live.
>
> Coming from C, Cargo.lock was the quiet hero: the CI machine compiles exactly the same dependency
> versions as my laptop, with zero effort.
>
> github.com/francfer-art/Pulso
>
> #Rust #RustLang #LearningInPublic #GitHubActions
