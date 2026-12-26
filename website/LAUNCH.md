# Launch checklist

Write website and documentation changes on `main`. GitHub Actions builds each update for the private
`https://dev.seyal.sh` site. When a beta or stable release is published by **Release Seyal**, the same workflow
builds `https://seyal.sh` from the release tag. The public site keeps serving its last deployment between releases.
Contributor-only alpha releases do not deploy the public site.

## One-time setup

1. Create two Cloudflare Pages [Direct Upload projects](https://developers.cloudflare.com/pages/get-started/direct-upload/), both
   with their Pages production branch set to `main`. This is a deployment label for the two projects.
   For example, use `seyal-dev` and `seyal-prod`. Create the dev project with a harmless placeholder page.
2. In the dev project, attach `dev.seyal.sh` under **Custom domains** and wait for it to become active.
   Then use [Cloudflare's Access instructions](https://developers.cloudflare.com/pages/platform/known-issues/#enable-access-on-your-pagesdev-domain)
   to protect the custom domain, the project's `pages.dev` host and `*.<project>.pages.dev`. In Zero Trust, verify
   the wildcard application exists and all three applications cover the entire host. Use an Allow policy
   for your email address and add testers' addresses as needed. Verify the custom domain, project address and a
   real preview address prompt for Access sign-in in a signed-out browser. Keep a harmless preview deployment
   available at that preview address for the CI check. To create one from a folder containing only your
   placeholder HTML, run `npx wrangler@4.176.1 pages deploy ./placeholder --project-name=seyal-dev --branch=access-check`
   and use the resulting preview address. This Pages deployment label does not create a Git branch.
3. In GitHub **Settings → Environments**, create `website-dev` and `website-production` and restrict deployments
   in both to `main`. For each, add the environment secret `CLOUDFLARE_API_TOKEN` using an account-scoped
   **Cloudflare Pages: Edit** token. Use separate tokens for independent rotation. Do not paste tokens into issue
   comments or commit them. The production environment can require a reviewer.
4. In **Settings → Secrets and variables → Actions → Variables**, set `CLOUDFLARE_ACCOUNT_ID`,
   `CLOUDFLARE_DEV_PROJECT`, `CLOUDFLARE_PRODUCTION_PROJECT` and `CLOUDFLARE_DEV_PREVIEW_HOST` (the bare preview
   hostname verified in step 2). Set `CLOUDFLARE_DEV_READY=1` only after Access works on all three hosts.
   Run **Deploy website** on `main` or wait for the next merge. Before uploading, the deploy job checks the root and
   `/docs/` on the three configured hosts for Cloudflare Access redirects. These checks sample the policy that you
   confirmed in the dashboard. Sign in and check the home page and docs.
5. Before the first public cutover, finish the language review below and resolve the
   [public website gate](https://github.com/seyal-org/seyal/issues/8) and
   [release gate](https://github.com/seyal-org/seyal/issues/26). Prepare the docs for that release in `main`.
   Set `CLOUDFLARE_PRODUCTION_READY=1`, run **Release Seyal** on `main` for the approved tag, and verify the
   successful production Pages deployment. Add `seyal.sh` in the production project's **Custom domains**.
   Follow the DNS changes Cloudflare displays and confirm TLS, the home page, Download, docs, sitemap and
   `/.well-known/security.txt` on the public domain. Set `SECURITY_TXT_URL` for its weekly freshness check.
   Keep the last GitHub Pages deployment at the old `github.io` address during migration.

For later releases, merge the release docs into `main` before running **Release Seyal**. Check the tag and the
Cloudflare deployment after the run. If the build or upload fails, the previous public deployment stays live.
Fix the cause and re-run failed jobs for that release. If docs in the tagged source need editing, ship the
fix from a new release tag.

## Build inputs

| Variable | Meaning |
|---|---|
| `SITE_URL` | Origin only, for example `https://seyal.sh`. Required for a production build. GitHub Actions sets this to the deployment's custom domain. |
| `BASE_PATH` | `''` on a custom domain, `/seyal` on the GitHub Pages project URL. Cloudflare deployments build at the root. |
| `HOST_TARGET` | `generic` (default), `github-pages`, `cloudflare`, `netlify`, `vercel`, `nginx`. Chooses the emitted header and redirect files. |
| `ANALYTICS_PROVIDER` | `none` (default, no analytics code in any bundle), `console`, `plausible`. Also `ANALYTICS_DOMAIN`, `ANALYTICS_ENDPOINT`, `ANALYTICS_WEB_VITALS_SAMPLE`. |
| `BLOG_ENABLED` | `1` builds the blog (routes, feeds, nav, sitemap, llms.txt). Default off: the blog is not part of the launch. The code, the post and their tests stay; `make site-blog-check` runs the site with it on. A scheduled rebuild is not needed while it is off. |
| `GOOGLE_SITE_VERIFICATION`, `BING_SITE_VERIFICATION` | Optional search engine tokens (see Search engines). |
| `ALLOW_UNREVIEWED_LANGS` | `1` overrides the language launch gate below. CI sets it for the private dev build only. |
| `SECURITY_TXT_URL` | Repository variable for the weekly freshness job in `ci-extended.yml`; unset skips it. Set it to `https://seyal.sh/.well-known/security.txt` after launch. |

## Host files

Build with the matching `HOST_TARGET` and `BASE_PATH=''` on a custom domain. `robots.txt`, `llms.txt` and `security.txt` are only
effective at the host root, so a custom domain is required for them.

| Host | Emitted file | Steps |
|---|---|---|
| Cloudflare Pages | `out/_headers`, `out/_redirects` | Connect the repository or upload `out/`. Output directory `website/out`, build `npm ci && npm run build`. Add the custom domain, then DNS (CNAME to `<project>.pages.dev`). |
| Netlify | `out/_headers`, `out/_redirects` (rules are `301!`) | Base `website`, publish `out`. Add the domain, set DNS as Netlify shows. |
| Vercel | `deploy/vercel.json` | Copy it to `website/vercel.json`. Root directory `website`, output `out`. Add the domain and DNS. |
| GitHub Pages | none (meta CSP and redirect stubs only; no response headers) | Settings, Pages, custom domain; DNS A/AAAA or CNAME as GitHub shows; tick Enforce HTTPS. Set the repository variables `SITE_URL` and `BASE_PATH` (empty). |
| nginx | `deploy/nginx.conf` | Include it in the `server` block, serve `out/`. |

## Analytics (default off)

Set `ANALYTICS_PROVIDER=plausible`, `ANALYTICS_DOMAIN=<site domain>` (and `ANALYTICS_ENDPOINT` for a proxy) at build time, create the
event names as goals in the provider (list on `/privacy/`), and check `/privacy/` now says visits are counted. Only Plausible is
implemented. Umami would need a new adapter in `site/analytics` (its event payload and endpoint differ); add it with its own tests and
privacy text before enabling it. A build counts only on the host of `SITE_URL`.

## Language review gate

All 64 entries in `site/langs.ts` are `reviewed: false`. `scripts/launch-gate.mjs` runs in `prebuild` and fails the build when `SITE_URL`
is a production host (not localhost, example.*, `*.github.io`, `*.pages.dev`, `*.vercel.app`, `*.netlify.app`) and any entry is
unreviewed. After a native speaker confirms an entry set `reviewed: true` (and update the matching assertion in `tests/langs.test.ts`),
or remove the entry. The private dev build uses `ALLOW_UNREVIEWED_LANGS=1` while review is pending. Public deployment runs the gate without the override.

The Tamil saying stays off the page until the owner confirms its spelling.

## Manual checks (not automated, cannot be claimed otherwise)

- Screen reader pass (VoiceOver on Safari) of Home, Features, a docs page, Download.
- Real iPhone and Android: scroll scenes, palette, theme and motion toggles, hero fallback.
- Firefox and Safari by hand (CI runs a smoke only).
- Real-GPU hero check on one Mac (CI uses software GL).
- Rich Results and structured-data validators; Search Console and Bing verification; submit the sitemap.
- Lighthouse on the deployed URL; `security.txt` reachable at `/.well-known/security.txt`.

## Rollback

Use the production project's [Pages rollback](https://developers.cloudflare.com/pages/configuration/rollbacks/)
to restore a previous production deployment. Dev follows a revert merged to `main`. Unset the appropriate
`CLOUDFLARE_*_READY` variable to pause future deploy jobs. If the rollout is halted for an access issue, also
restore the Access policy before resuming private deployments.

## Search engines

Tokens are supplied at deploy time and are never committed. Prefer a DNS TXT record: it needs no code and survives redeploys. The meta
tags are the fallback: set `GOOGLE_SITE_VERIFICATION` and/or `BING_SITE_VERIFICATION` (the token only) as build variables and the home
page emits `<meta name="google-site-verification">` and `<meta name="msvalidate.01">`. Unset, nothing is emitted.

1. Google Search Console: add the domain property for the production domain and verify it (DNS TXT record recommended; the meta tag is
   the fallback). Submit `https://<SITE_URL>/sitemap.xml`. After about a week check the page indexing and Core Web Vitals reports.
2. Bing Webmaster Tools: sign in and import the site from Google Search Console, or add the site and verify it by DNS or the meta
   tag. Submit the same sitemap.
3. IndexNow is not implemented: the site is static, so it would need a key file and a deploy hook. Search engines find changes
   through the sitemap.

The labels of these consoles change; follow the current on-screen steps.
