# Deployment

Pulso is a static site. GitHub Actions builds it and GitHub Pages hosts it, and optionally Cloudflare
sits in front for a custom domain, caching and protection.

## How the automation works

| Workflow | When | What |
|---|---|---|
| `ci.yml` | every push and pull request | `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` |
| `deploy.yml` | weekdays at 22:30 UTC (backup at 01:30 UTC), and by hand | `pulso run` (download + build), commit `data/` if it changed, deploy |
| `deploy.yml` | every push to `main` | `pulso build` from the committed data (no network), deploy |

- Only `public/` is uploaded to Pages, so nothing else in the repository is reachable from the site.
- The data commit is made with the workflow's own token, which never triggers another workflow run, so
  there are no loops.
- GitHub disables scheduled workflows after 60 days without repository activity. The daily data commits
  count as activity, so this only matters if the job keeps failing for two months.
- To run the daily job by hand: **Actions → Deploy site → Run workflow**.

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
