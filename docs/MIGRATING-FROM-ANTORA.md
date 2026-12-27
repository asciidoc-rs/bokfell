# Migrating from Antora

Bokfell reads Antora's content layout directly, so most migrations are a
playbook translation — the content repositories usually need no changes
at all.

## What carries over unchanged

- **The content layout**: `antora.yml` at each content root and the
  `modules/<module>/{pages,partials,images,attachments,examples}` tree.
  Bokfell reads `name`, `title`, `version` (`~` for versionless),
  `display_version`, `prerelease`, `nav`, `start_page`, and
  `asciidoc.attributes`. A `start_page` other than the index page gets a
  redirect from the index URL, unless an index page exists.
- **Page aliases**: each ID in a page's `page-aliases` attribute gets a
  redirect page, and references to it resolve to the page. As in Antora,
  an alias that is a page or is claimed twice fails the build.
- **Distributed component versions**: several content sources whose
  `antora.yml` files share a `name` and `version` build one component
  version. Where the descriptors disagree, the later source's key wins.
- **Private files**: a file whose path within its family contains a
  segment starting with `_` can be included but is not published. Only
  `.adoc` files under `pages/` become pages.
- **Resource IDs**: `version@component:module:family$path` references in
  xrefs and includes (`partial$note.adoc`, `example$config.yml`,
  `image::name.png[]` through the module's images family).
- **Page attributes**: `page-version`, `page-component-version`,
  `page-component-title`, `page-component-latest-version`, and the rest
  of Antora's `page-component-*` attributes, plus `page-module`,
  `page-relative-src-path`, `attachmentsdir`, `examplesdir`, and
  `partialsdir`, and the `page-origin-*` and `page-edit-url` attributes
  (except `page-origin-private`).
- **Navigation**: `nav.adoc` files listed in `antora.yml`, rendered as
  nested lists. A list's title is the parent of its items.
- **Page navigation**: breadcrumbs, a list of the page's sections
  (`page-toclevels` and `page-toctitle` adjust it, and `page-toclevels: 0`
  turns it off), and links to the previous and next page when
  `page-pagination` is set (only one of them for `prev` or `next`).
  They skip attachments and images in the navigation, which Antora links
  to.
- **URL rules**: the `ROOT` component and module segments drop out of
  URLs, versionless components omit the version segment, images publish
  under `_images/`, and the latest version is the first non-prerelease in
  Antora's version ordering.

## Translating the playbook

```yaml
# antora-playbook.yml                # bokfell.yml
site:                                site:
  title: My Docs                       title: My Docs
  url: https://example.com             url: https://example.com
  start_page: comp::index.adoc         start_page: comp::index.adoc
content:                             content:
  sources:                             sources:
  - url: https://example.com/r.git     - url: https://example.com/r.git
    branches: [main, v2.*]               branches: [main, v2.*]
    tags: [v1.*, '!v1.0.*']              tags: [v1.*, '!v1.0.*']
    start_path: docs                     start_path: docs
                                         version_from_ref: true  # optional
asciidoc:                            asciidoc:
  attributes:                          attributes:
    page-pagination: ''                  page-pagination: ''
output:                              output:
  dir: build/site                      dir: build/site
runtime:                             runtime:
  cache_dir: .cache/bokfell            cache_dir: cache
```

`site.url` works as in Antora: with an absolute URL, pages get canonical
links (to the newest version of the page that is not a prerelease) and the
site gets a sitemap; a path such as `/docs` only tells the 404 page where
the site is served. The `site-title` and `site-url` attributes are set too.
Two details differ from Antora on purpose:

- `404.html` is written without a `site.url` as well, for a site served
  from the root of its host. A `404.adoc` page in the `ROOT` module of a
  versionless `ROOT` component replaces it.
- Sitemap entries have no `lastmod`. Antora states the time of the build,
  not of the page's last change.

`edit_url` works as in Antora, on a source or on `content` for all of
them: by default, pages from GitHub, GitLab, Bitbucket, and Pagure get an
"Edit this page" link, `false` turns it off, and a pattern such as
`'{web_url}/blob/{refname}/{path}'` serves other hosts. The pages of a
`path` source inside a git repository link to that repository's remote and
current branch. Antora's default UI links to the local file instead unless
the `CI` variable is set; in Bokfell, `bokfell serve` opens local files.

A source can list several content roots with `start_paths` in place of
`start_path`, with Antora's patterns: `[docs, 'crates/*', '!crates/x']` or
`'{docs,guide}'`.

Local directories use `- path: ../repo/docs` instead of `url`, one source
per content root. Branch and
tag patterns support `*` globs, `!` negation, and `HEAD`.

## Failing the build on warnings

By default, `bokfell build` exits 0 when it reports only warnings, such
as a broken xref, a missing include, or an image it cannot find. To
reject those in CI, use the same option as in Antora:

```sh
bokfell build --log-failure-level=warn
```

As in Antora, the build reports every warning and writes the site before
it exits non-zero. Two things differ:

- The levels are `warn` and `error` (the default). Bokfell's errors
  always fail the build, so there is no `fatal` or `none`.
- It is a command-line option only. The playbook key
  `runtime.log.failure_level` and the `ANTORA_LOG_FAILURE_LEVEL`
  environment variable have no equivalent.

## What Bokfell adds

- `version_from_ref: true` derives a source's component version from the
  matched git ref name instead of `antora.yml`.
- `coverage:` / `coverage_prefix:` per source attach spec-coverage JSON
  (verified-percentage badges, block shading, a `/coverage.html`
  dashboard).
- Version-to-version diffs by default, `--diff-base <ref>` for PR
  previews, and a `/whats-changed.html` index.
- `bokfell serve` with live reload and click-to-source editing.
- Built-in client-side search — no site extension needed.
- One static binary; no Node.js installation.

## Not (yet) supported

- Antora **extensions** and Asciidoctor extensions (Bokfell has no
  JavaScript runtime; renderer features come from `asciidoc-html5`).
- **UI bundles**: theming is a directory of file overrides
  (see [THEMING.md](THEMING.md)), not a zipped UI project.
- Git credential configuration (on the roadmap — `PLAN.md` §10).
- `urls.redirect_facility`: redirects are always HTML pages, Antora's
  default (`static`).
- `site.robots`: add a `robots.txt` to the published site yourself.
- Resource IDs in **image targets** (`image::module:name.png[]`): only
  paths within the page's own module resolve. The build warns about
  the others, and about images it cannot find.
- AsciiDoc constructs the `asciidoc-html5` renderer does not cover yet
  render as visible `<!-- unsupported -->` comments rather than silently
  disappearing.
