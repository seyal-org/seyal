# Launch checklist

Short and factual. Build details are in [README.md](README.md). The production domain is `https://seyal.sh`.
Cloudflare manages its DNS; GitHub Pages has no custom domain configured yet. The production build remains gated
on native review of the name spellings below.

## Build inputs

| Variable | Meaning |
|---|---|
| `SITE_URL` | Origin only, for example `https://seyal.sh`. Required for a production build. In GitHub Actions it is the repository variable `SITE_URL`. |
| `BASE_PATH` | `''` on a custom domain, `/seyal` on the GitHub Pages project URL. Repository variable `BASE_PATH`, used only when `SITE_URL` is set. |
| `HOST_TARGET` | `generic` (default), `github-pages`, `cloudflare`, `netlify`, `vercel`, `nginx`. Chooses the emitted header and redirect files. |
| `ANALYTICS_PROVIDER` | `none` (default, no analytics code in any bundle), `console`, `plausible`. Also `ANALYTICS_DOMAIN`, `ANALYTICS_ENDPOINT`, `ANALYTICS_WEB_VITALS_SAMPLE`. |
| `BLOG_ENABLED` | `1` builds the blog (routes, feeds, nav, sitemap, llms.txt). Default off: the blog is not part of the launch. The code, the post and their tests stay; `make site-blog-check` runs the site with it on. A scheduled rebuild is not needed while it is off. |
| `GOOGLE_SITE_VERIFICATION`, `BING_SITE_VERIFICATION` | Optional search engine tokens (see Search engines). |
| `ALLOW_UNREVIEWED_LANGS` | `1` overrides the language launch gate below. Leave it unset. |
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

For `seyal.sh`, keep the existing GitHub Pages workflow. After the language review gate passes:

1. Set `seyal.sh` as the repository's Pages custom domain. GitHub must know the domain before DNS points at it.
2. In Cloudflare DNS, replace any conflicting apex records with GitHub Pages' current apex records from [GitHub's custom-domain instructions](https://docs.github.com/en/pages/configuring-a-custom-domain-for-your-github-pages-site/managing-a-custom-domain-for-your-github-pages-site). Use DNS-only records while GitHub checks the domain and issues its certificate. Add `www` as directed there if it should redirect to the apex. Verify the effective DNS rather than assuming Cloudflare's proxied IPs identify the origin.
3. Set repository variables `SITE_URL=https://seyal.sh` and `BASE_PATH` to an empty string, then run the Pages workflow and enable Enforce HTTPS once GitHub has issued the certificate.
4. Check the live home, Download, docs, sitemap and `/.well-known/security.txt`, then set `SECURITY_TXT_URL` for the weekly freshness job.

## Analytics (default off)

Set `ANALYTICS_PROVIDER=plausible`, `ANALYTICS_DOMAIN=<site domain>` (and `ANALYTICS_ENDPOINT` for a proxy) at build time, create the
event names as goals in the provider (list on `/privacy/`), and check `/privacy/` now says visits are counted. Only Plausible is
implemented. Umami would need a new adapter in `site/analytics` (its event payload and endpoint differ); add it with its own tests and
privacy text before enabling it. A build counts only on the host of `SITE_URL`.

## Language review gate

All 64 entries in `site/langs.ts` are `reviewed: false`. `scripts/launch-gate.mjs` runs in `prebuild` and fails the build when `SITE_URL`
is a production host (not localhost, example.*, `*.github.io`, `*.pages.dev`, `*.vercel.app`, `*.netlify.app`) and any entry is
unreviewed. After a native speaker confirms an entry set `reviewed: true` (and update the matching assertion in `tests/langs.test.ts`),
or remove the entry. `ALLOW_UNREVIEWED_LANGS=1` overrides it on purpose and is printed in the build log.

The Tamil saying stays off the page until the owner confirms its spelling.

## Manual checks (not automated, cannot be claimed otherwise)

- Screen reader pass (VoiceOver on Safari) of Home, Features, a docs page, Download.
- Real iPhone and Android: scroll scenes, palette, theme and motion toggles, hero fallback.
- Firefox and Safari by hand (CI runs a smoke only).
- Real-GPU hero check on one Mac (CI uses software GL).
- Rich Results and structured-data validators; Search Console and Bing verification; submit the sitemap.
- Lighthouse on the deployed URL; `security.txt` reachable at `/.well-known/security.txt`.

## Rollback

`pages.yml` deploys on every push to `main` that touches `website/`. Roll back with `git revert <commit>` and let it redeploy, or re-run
the Pages workflow on an earlier commit. The Starlight site is the commit before the cutover. On a host change keep the old URL
serving redirects for at least one release cycle.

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
