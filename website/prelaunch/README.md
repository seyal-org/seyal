# Informational site

This package supports the first public website launch in [#8](https://github.com/seyal-org/seyal/issues/8). It contains the landing page, a 404 page, and crawler files. The homepage displays the brand `Seyal` and its Tamil origin `செயல்`. The meaning is documented in the [University of Madras Tamil Lexicon, p. 1604](https://protamil.com/tamil-dictionaries/chennai-univercity-tamil-lexicon-dictionary/tamil-lexicon-dictionary-1604.html). The page points to project status, contribution, and support resources while [release verification](https://github.com/seyal-org/seyal/issues/26) is pending.

Package the reviewed revision from the repository root:

```sh
python3 -I website/prelaunch/package.py /tmp/seyal-prelaunch.zip
unzip -l /tmp/seyal-prelaunch.zip
```

The ZIP contains only the files listed in `package.py`, with the Cloudflare routing files at its root. Upload it to the `seyal-prod` Pages project as a production deployment. Before attaching the custom domain, verify the project deployment has the expected homepage, assets, sitemap, and 404 response. Repeat the checks on `https://seyal.sh` after attaching it. Use the homepage's canonical HTTPS URL when submitting the sitemap.
