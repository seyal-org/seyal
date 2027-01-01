# Launch checklist

Cloudflare Pages project `seyal-prod` serves `https://seyal.sh`; the current public build was uploaded
directly. For later releases, merge website and documentation changes to `main` before publishing the tag.
After **Release Seyal** publishes a cleared beta or stable release, it builds and deploys from the commit the
workflow ran at, which is the tag's commit unless the release promotes a beta.
Between releases the public site serves the last successful deployment. Use the local build in
[README.md](README.md) to review changes.

## One-time setup

1. The Cloudflare Pages [Direct Upload project](https://developers.cloudflare.com/pages/get-started/direct-upload/)
   `seyal-prod` already exists with `seyal.sh` attached. Keep its production branch set to `main`.
   This Pages deployment label makes the upload the production deployment. GitHub Actions checks out the
   chosen release tag as build input.
2. In GitHub **Settings → Environments**, create `website-production` and restrict deployments to `main`.
   Add the environment secret `CLOUDFLARE_API_TOKEN` using an account-scoped **Cloudflare Pages: Edit** token.
   The production environment can require a reviewer.
3. In **Settings → Secrets and variables → Actions → Variables**, set `CLOUDFLARE_ACCOUNT_ID` and
   `CLOUDFLARE_PRODUCTION_PROJECT`.
4. For automated release deployment, resolve the [public website gate](https://github.com/seyal-org/seyal/issues/8)
   and [release gate](https://github.com/seyal-org/seyal/issues/26). Prepare the docs in `main`, set `CLOUDFLARE_PRODUCTION_READY=1`,
   run **Release Seyal** for the approved tag, and verify the production Pages deployment. Confirm TLS,
   Home, Download, docs, sitemap and `/.well-known/security.txt` on the public domain. Set
   `SECURITY_TXT_URL` for its weekly freshness check.

For later releases, merge the release docs into `main` before running **Release Seyal**. Check the tag and the
Cloudflare deployment after the run. If the build or upload fails, the previous public deployment stays live.
Fix the cause and re-run failed jobs for that release, unless `main` has newer docs or a newer release is
out: a re-run builds that run's older commit, so start a new **Deploy website** run instead. To publish docs merged after a release, such
as its version and checksum, run **Deploy website** from `main` with the latest stable tag. A newer
beta does not block it. The build rejects a stable tag after a later stable release, and a beta tag after any
later release:

```sh
gh workflow run pages.yml --ref main -f release_tag=v1.0.0
```

This publishes only the website. It does not build, change or release the app.
It needs the same clearance, `CLOUDFLARE_PRODUCTION_READY=1` and environment as a release. Without that
variable the job is skipped and the run still looks successful.

## Build inputs

| Variable | Meaning |
|---|---|
| `SITE_URL` | Origin only, for example `https://seyal.sh`. Required for a production build. GitHub Actions sets this to the deployment's custom domain. |
| `BASE_PATH` | `''` on a custom domain, `/seyal` on the GitHub Pages project URL. Cloudflare deployments build at the root. |
| `HOST_TARGET` | `generic` (default), `github-pages`, `cloudflare`, `netlify`, `vercel`, `nginx`. Chooses the emitted header and redirect files. |
| `ANALYTICS_PROVIDER` | `none` (default, no analytics code in any bundle), `console`, `plausible`. Also `ANALYTICS_DOMAIN`, `ANALYTICS_ENDPOINT`, `ANALYTICS_WEB_VITALS_SAMPLE`. |
| `GOOGLE_SITE_VERIFICATION`, `BING_SITE_VERIFICATION` | Optional search engine tokens (see Search engines). |
| `ALLOW_UNREVIEWED_LANGS` | `1` overrides the language launch gate below. Leave it unset for public builds. |
| `SECURITY_TXT_URL` | Repository variable for the weekly freshness job in `ci-extended.yml`; unset skips it. Set it to `https://seyal.sh/.well-known/security.txt` after launch. |

Blog posts are published by the release that carries them, so date a post for the release day.

## Host files

Build with the matching `HOST_TARGET` and `BASE_PATH=''` on a custom domain. `robots.txt`, `llms.txt` and `security.txt` are only
effective at the host root, so a custom domain is required for them.

| Host | Emitted file | Steps |
|---|---|---|
| Cloudflare Pages | `out/_headers`, `out/_redirects` | The release workflow builds and uploads `website/out`. Attach the custom domain and follow the DNS instructions above. |
| Netlify | `out/_headers`, `out/_redirects` (rules are `301!`) | Base `website`, publish `out`. Add the domain, set DNS as Netlify shows. |
| Vercel | `deploy/vercel.json` | Copy it to `website/vercel.json`. Root directory `website`, output `out`. Add the domain and DNS. |
| GitHub Pages | none (meta CSP and redirect stubs only; no response headers) | The old deployment remains available during cutover. |
| nginx | `deploy/nginx.conf` | Include it in the `server` block, serve `out/`. |

For local verification, build the full site with `SITE_URL=https://seyal.sh BASE_PATH='' HOST_TARGET=cloudflare npm run build`. The production workflow uploads `out/` to `seyal-prod` only after a cleared release. The custom domain is already attached.

## Analytics (default off)

Set `ANALYTICS_PROVIDER=plausible`, `ANALYTICS_DOMAIN=<site domain>` (and `ANALYTICS_ENDPOINT` for a proxy) at build time, create the
event names as goals in the provider (list on `/privacy/`), and check `/privacy/` now says visits are counted. Only Plausible is
implemented. Umami would need a new adapter in `site/analytics` (its event payload and endpoint differ); add it with its own tests and
privacy text before enabling it. A build counts only on the host of `SITE_URL`.

## Language review gate

The public hero reads `site/public-langs.ts`, which shows the name in English, Tamil, Malayalam, Hindi and Kannada, all treated alike. The 64 proposed spellings in `site/langs.ts` stay out of the public browser bundle. `scripts/launch-gate.mjs` checks the public list on production builds and rejects an unreviewed spelling other than the brand and its source word. After native-speaker review, set `reviewed: true` in the public list. `ALLOW_UNREVIEWED_LANGS=1` overrides the gate on purpose and is printed in the build log; leave it unset for production.

Page text gives the meaning of the name ("Seyal means action") and does not name or favour a language.

## Manual checks (not automated, cannot be claimed otherwise)

- Screen reader pass (VoiceOver on Safari) of Home, Features, a docs page, Download.
- Real iPhone and Android: scroll scenes, palette, theme and motion toggles, hero fallback.
- Firefox and Safari by hand (CI runs a smoke only).
- Real-GPU hero check on one Mac (CI uses software GL).
- Rich Results and structured-data validators; Search Console and Bing verification; submit the sitemap.
- Lighthouse on the deployed URL; `security.txt` reachable at `/.well-known/security.txt`.

## Count downloads

GitHub counts every download of a release file, Homebrew installs included. No tracking is needed in the app or on the site:

```sh
gh api 'repos/seyal-org/seyal/releases?per_page=100' --jq '.[] | select(.draft == false) | [.tag_name, ([.assets[] | select(.name | endswith(".zip")) | .download_count] | add)] | @tsv'
```

The number counts downloads, not people. Update checks and visits to the site are not counted.

## Rollback

Use the production project's [Pages rollback](https://developers.cloudflare.com/pages/configuration/rollbacks/)
to restore a previous production deployment. Unset `CLOUDFLARE_PRODUCTION_READY` to pause future deploy jobs,
then restore the source in a follow-up PR. The old GitHub Pages address retains its previous snapshot.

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
