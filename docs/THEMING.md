# Theming

The built-in theme compiles into the `bokfell` binary. Pass a theme
directory with `--theme <dir>` (on `build` and `serve`) to replace the
built-in `layout.html` — that is the one file a theme overrides today.
There are no zipped UI bundles; link any custom stylesheets or scripts
from your replacement layout.

## Overriding the layout

A `layout.html` in the theme directory replaces the built-in page
template ([`theme/templates/layout.html`](../theme/templates/layout.html)
is the reference). Templates use [minijinja] — Jinja2 syntax.

[minijinja]: https://docs.rs/minijinja

Every page renders through the template with this context:

| Variable | Contents |
|----------|----------|
| `site.title` | The playbook's site title. |
| `site.url` | The playbook's `site.url`, as written there. Absent when not set. |
| `page.title_text` | Page title as plain text (for `<title>`). |
| `page.title_html` | Page title as inline HTML (for the `<h1>`); absent for untitled pages. |
| `page.description` | The page's `description` attribute as plain text, for `<meta name="description">`. Absent when not set. |
| `page.contents` | The rendered page body (embedded HTML) — emit with `\| safe`. |
| `page.url` | The page's site-root-relative URL. |
| `page.breadcrumbs` | The path to the page: a list of `text` (plain text) and `href` (absent for a label without a link). It starts with the component's title and ends with the page itself. Empty on generated pages. |
| `page.previous` / `page.next` | The neighbors of the page in navigation order, each with `text` and `href`. Absent when there is none. Present whether or not the author asked for pagination. |
| `page.pagination` | The value of the `page-pagination` attribute, often an empty string; `none` when not set. The built-in layout shows `page.previous` and `page.next` when it is set, or only one of them for `prev` or `next`. |
| `page.toc_html` | Links to the page's sections as nested `<ul>` lists (`\| safe`), down to the level in the `page-toclevels` attribute (default 2). Absent when the page has no sections. |
| `page.toc_title` | The heading for that list: the `page-toctitle` attribute, or `Contents`. |
| `bokfell_version` | The generator version. |
| `nav_html` | The component version's navigation tree as nested `<ul>` lists, links relativized to the page (`\| safe`). |
| `versions_html` | The page-version selector, empty for single-version components (`\| safe`). |
| `css_href` / `home_href` | Links to the stylesheet and the site root, relative to the page (from the site's root path on the 404 page). |
| `edit_href` | The web page to edit the page's source file on. Absent when not known or turned off (`edit_url` in the playbook). |
| `canonical_href` | The absolute URL for `<link rel="canonical">`. Absent when `site.url` is not an absolute URL, and for a page that only exists in prerelease versions. |
| `coverage` | Spec-coverage badge data when the page has coverage: `percent`, `verified`, `uncovered`, `level` (`high`/`mid`/`low`), `dashboard_href`. Absent otherwise. |
| `diff` | Change-badge data when the page changed against its diff base: `base_label`, `new_page`, `added`, `removed`, `edited`, `changes_href`. Absent otherwise. |
| `overlay_json` / `overlay_script_href` | The overlay payload and script for coverage/diff shading and click-to-source editing. Emit both exactly as the built-in layout does to keep those features. |
| `search_script_href` | The search client script (page-relative). |

The same template renders the generated `404.html`. A host serves that
page at whatever URL was requested, so its links start with `/`; use the
`*_href` values rather than writing relative links in your layout.

Pre-relativized `*_href` values and the `*_html` fragments are already
escaped or generated — emit them with `| safe`.

## Keeping the built-in features

The overlay and search clients find their elements by ID, so a custom
layout keeps the features by preserving these hooks:

- `<input id="bokfell-search">` and `<div id="bokfell-search-results">`
  for search, plus the `search_script_href` script tag.
- `<button id="bokfell-cov-toggle">` and
  `<button id="bokfell-diff-toggle">` for the coverage/diff badges, plus
  the `overlay_json` payload block and `overlay_script_href` script tag,
  emitted exactly as in the built-in layout.
- An `<article>` inside `<main class="doc">` wrapping `page.contents` —
  the overlay pairs rendered blocks inside it.

Omit any of them and the corresponding feature simply switches off for
your theme; nothing else breaks.

## Styling

The built-in stylesheet publishes as `_/bokfell.css`
([`theme/assets/bokfell.css`](../theme/assets/bokfell.css) is the
reference). It keys colors off CSS custom properties (`--bf-*`) with a
`prefers-color-scheme: dark` override, so a lightweight restyle can be a
`layout.html` that links your own stylesheet after `css_href` and
redefines the variables.

## Code blocks

Source blocks are highlighted while the site builds, with no script in
the page. `page.contents` already carries the result: `<span>` elements
whose classes name the kind of token (`comment`, `keyword`, `string`,
`entity name function`, …). The built-in stylesheet colors them inside
`pre.highlight` from the `--bf-tok-*` variables, so redefining those
restyles the code.

A block with no language, or one Bokfell has no grammar for (AsciiDoc,
TOML and TypeScript, for example), stays plain text.

To use highlight.js or Prettify from your own layout instead, set the
`source-highlighter` attribute to `highlight.js` or `prettify` in the
playbook. Bokfell then leaves the blocks for that script to highlight.
Bokfell does not load the script itself, so with the built-in layout
those blocks stay plain.
