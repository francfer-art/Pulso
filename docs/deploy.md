# Deployment

Pulso is a static site. GitHub Actions builds it and GitHub Pages hosts it, and optionally Cloudflare
sits in front for a custom domain, caching and protection.

## How the automation works

| Workflow | When | What |
|---|---|---|
| `ci.yml` | every push and pull request | `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` |
| `deploy.yml` | weekdays at 22:30 UTC via an external trigger (see below), GitHub's own schedule as a backup, and by hand | `pulso run` (download + build), commit `data/` if it changed, deploy |
| `deploy.yml` | every push to `main` | `pulso build` from the committed data (no network), deploy |

- Only `public/` is uploaded to Pages, so nothing else in the repository is reachable from the site.
- Every build also recomputes the strategy lab (backtests, overfitting checks, Monte Carlo on all CPU
  cores). The log prints how long each part took, e.g. "Strategy lab: 11 markets and 4 portfolios.
  Backtests and overfitting checks 0.6 s, Monte Carlo 2.2 s on 8 threads, regime study 0.1 s."
- The daily data commit includes `data/lab/YYYY-MM-DD.json`, the lab's record of the day (~30 KB).
- The data commit is made with the workflow's own token, which never triggers another workflow run, so
  there are no loops.
- GitHub's `schedule` event is best effort: in this repository it was dropped most nights and once ran
  about 12 hours late (Nov 30 - Dec 1, 2026). That is why the daily run is started from outside.
- To run the daily job by hand: **Actions → Deploy site → Run workflow**.

## Daily trigger from outside GitHub

A free cron service (cron-job.org) calls GitHub's API every weekday at 22:30 UTC to start the workflow, the
same as pressing **Run workflow**. The token lives only in that service, never in this repository.

1. **Token** (GitHub → Settings → Developer settings → Personal access tokens → Fine-grained tokens →
   Generate new token):
   - Name `pulso-daily-trigger`, an expiration date (note it in your calendar).
   - Repository access: **Only select repositories → Pulso**.
   - Repository permissions: **Actions: Read and write**. Nothing else (Metadata: read-only is added
     automatically). With this scope a leaked token can start or cancel runs of this repository, but
     cannot read secrets or change code.
2. **Cron job** (cron-job.org → Create cronjob):
   - URL: `https://api.github.com/repos/francfer-art/Pulso/actions/workflows/deploy.yml/dispatches`
   - Schedule: custom, Monday to Friday at 22:30, **time zone UTC**.
   - Advanced → Request method **POST**; headers `Accept: application/vnd.github+json`,
     `Authorization: Bearer <token>`, `X-GitHub-Api-Version: 2022-11-28`, `Content-Type: application/json`;
     request body `{"ref":"main"}`.
   - Enable failure notifications by email.
3. **Check**: "Test run" must answer **HTTP 204** (no content). A new "Deploy site" run then appears in
   Actions with the event `workflow_dispatch`. 401 means a wrong or expired token; 403, missing the
   Actions permission; 404, a wrong URL or a token without access to the repository.
4. **When the token expires**, generate a new one and replace it in the cron job's header.

## One-time GitHub setup

1. **Settings → Pages → Build and deployment → Source: GitHub Actions** (already done).
2. **Settings → Actions → General → Workflow permissions**: "Read and write permissions" is *not*
   needed. Each job asks for exactly what it uses in the workflow file.

## Custom domain + Cloudflare

Cloudflare can only sit in front of a domain whose DNS it manages. A `*.github.io` address can't be
proxied, so you need your own domain (about €10/year at any registrar, or through Cloudflare Registrar).

1. **Add the domain to Cloudflare** (free plan) and switch the registrar's nameservers to the two
   Cloudflare gives you.
2. **DNS records**, with the proxy **off** (grey cloud) for now:
   - Apex domain (`example.com`): four `A` records to `185.199.108.153`, `185.199.109.153`,
     `185.199.110.153`, `185.199.111.153`.
   - Or a subdomain (`pulso.example.com`): one `CNAME` to `francfer-art.github.io`.
3. **GitHub → Settings → Pages → Custom domain**: enter the domain and save. Wait until the DNS check
   passes and GitHub issues its certificate, then tick **Enforce HTTPS**. (With Actions-based
   deployments no `CNAME` file is needed.)
4. **Turn the Cloudflare proxy on** (orange cloud) for those records.
5. **Cloudflare → SSL/TLS → Overview: Full (strict)**. Then **Edge Certificates**: enable
   *Always Use HTTPS* and, once everything works, *HSTS*.
6. **Tell the build its new address**: GitHub → Settings → Secrets and variables → Actions →
   **Variables** → `SITE_URL` = `https://your-domain/` (with the trailing slash). Canonical and
   Open Graph links will use it.
7. **Optional, cache purge after each deploy**: create a Cloudflare API token with only the
   *Zone → Cache Purge* permission for this zone, then add two repository **secrets**:
   `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ZONE_ID` (on the zone's Overview page). The deploy job uses
   them only if both exist. Without them, visitors may see the previous version for up to 10 minutes
   (GitHub Pages' cache lifetime).
8. **Optional hardening**, with Cloudflare → Rules → Transform Rules → *Modify response header*:
   `X-Content-Type-Options: nosniff`, `Referrer-Policy: strict-origin-when-cross-origin` and
   `Content-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:`.
   GitHub Pages can't set custom headers itself.

Never put an API token in the repository: tokens belong only in GitHub secrets.
