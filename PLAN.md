# Plan: an Antora-class documentation site generator in Rust

> Status: founding plan, moved here from `asciidoc-rs/asciidoc-html5` where
> the initial discussion took place. This document evolves into
> `ARCHITECTURE.md` as milestones land; until then it is the source of truth
> for goals, architecture, and decisions.

## 1. Summary

The next stage of the asciidoc-rs project is a **documentation site
generator**: a single static binary that aggregates AsciiDoc content from one
or more git repositories, organizes it into versioned components, and publishes
a cross-linked, navigable static site — the job [Antora](https://antora.org)
does for the Asciidoctor ecosystem — built on `asciidoc-parser` and
`asciidoc-html5`.

It adopts Antora's proven **content model** (components, versions, modules,
families, resource IDs) and repository-side file formats (`antora.yml`,
`nav.adoc`, the standard directory set), while replacing Antora's Node.js
pipeline, Handlebars UI bundles, and Asciidoctor.js converter with a Rust
engine. On top of that baseline it adds three capabilities Antora does not
have:

1. **Version-to-version and PR diffs** — rendered pages that highlight what
   changed in a spec/document between published versions, or in a proposed
   update on a branch/pull request.
2. **Spec coverage overlays** — surfacing which portions of a spec are
   tested/verified/known-good, generalizing the spec-driven-development (SDD)
   marker system already used in `asciidoc-parser` and `asciidoc-html5`.
3. **Live preview and editing** — a built-in dev server with file watching,
   incremental rebuilds, and browser live-reload (in the spirit of
   `zola serve`), extended with click-to-source editing.

## 2. Goals and non-goals

**Goals**

- One `build` command from a playbook to a complete static site: multi-repo,
  multi-version, cross-referenced, with navigation, redirects, sitemap, and
  search.
- A single, dependency-free binary (`cargo install` / prebuilt releases). No
  Node, npm, or Ruby anywhere in the pipeline.
- Dogfooding from the first milestone: replace the `antora-playbook-local.yml`
  + npm toolchain that currently builds the `asciidoc-html5` repo's `docs/`
  component, and
  eventually build the whole asciidoc-rs documentation site.
- Fast enough that watch-mode rebuilds feel instant on a large site
  (parallel conversion, incremental rebuilds keyed on the dependency graph).
- The three differentiators above as first-class subsystems, not bolt-ons.

**Non-goals**

- Not a general-purpose SSG (no Markdown, no blogging/taxonomy features —
  Zola, Hugo, and mdBook cover that space). AsciiDoc documentation sites only.
- No compatibility with Antora **UI bundles** (Handlebars zips) or Antora
  **pipeline extensions** (Node modules). Content repositories are compatible;
  the site-level toolchain is not.
- No WYSIWYG editor. "Live editing" means fast source-level round-trips
  (watch, reload, click-to-source), not a rich-text control.
- Not a hosted service; output is static files plus an optional local dev
  server.

## 3. Name

**The project is named Bokfell** (Old Norse *bókfell*, "book-skin" — the
prepared vellum a manuscript is written on; the surface the sagas survive
on). Availability verified 2026-09-05: `bokfell` is unregistered on
crates.io, npm, and PyPI, and web searches surface no software project,
product, or organization using the name. Repo: `asciidoc-rs/bokfell`;
binary and crate prefix: `bokfell`.

Naming history: "Ascribe" was dropped as already in use in software
development. Two vetted rounds of alternatives preceded Bokfell; the
shortlist runner-up was `docent` (free on crates.io; a docent guides
visitors through a collection). Checked and rejected: pecia, quair,
vademecum, uncial, scrivano, emend, fascicle, cicerone (free in part, but
weaker fits or partial registry collisions); colophon, exemplar,
palimpsest, scriptorium, quire, octavo, ductus, stemma (crates.io taken);
variorum (LLNL HPC project), bindery (bindery.info), chapbook (Twine 2
story format), adscript (a programming language), skribo (dormant Rust
text-layout crate); quarto, foliant, vellum (established doc tools).

## 4. One project, or components first?

**Recommendation: a single new repository**, structured as a Cargo workspace of
focused crates (§6), with no independent projects built beforehand. Rationale:

- The heavy prerequisites already exist as products of `asciidoc-html5` and
  `asciidoc-parser`: parsing, inline substitution, block rendering with an
  embedded (body-only) output mode, document catalogs, always-on source maps,
  include resolution with safe-mode jails, and an `AssetWriter` seam for file
  side effects. The generator is a *consumer* of these crates.
- The pieces that are new — content aggregation, the site catalog, theming, the
  dev server, diffing, coverage overlays — are only meaningful in the
  generator's context. Splitting them into standalone projects would create
  version-coordination overhead with no independent users yet. A workspace
  gives the same modularity (separately publishable crates) inside one repo,
  one issue tracker, one CI.
- The one component with plausible standalone value is the **AsciiDoc-aware
  diff engine** (diff two documents → annotated HTML). It should be its own
  *crate* in the workspace so it can be published and consumed independently
  (e.g. by a future CLI `adoc diff`), but it does not need its own repo.
- Upstream gaps discovered along the way (e.g. finer-grained inline source
  spans) are filed as issues on `asciidoc-parser`/`asciidoc-html5`, not spun
  into new projects. The critical seams were verified to exist already —
  see §8.

## 5. What we take from Antora, and what we deliberately change

Antora (Node.js, MPL-2.0, `@antora/*` packages) runs a linear pipeline:
playbook building → content aggregation (isomorphic-git, bare no-checkout
clones into a cache) → content classification into a **ContentCatalog** of
virtual files with 5-coordinate resource IDs → document conversion
(Asciidoctor.js with catalog-aware include/xref resolution) → navigation
building (from `nav.adoc` lists) → page composition (Handlebars UI bundle) →
redirects → sitemap → publishing. Everything between aggregation and publish
operates on in-memory virtual files.

### Adopted (repository-side compatibility)

Content repositories that work with Antora should work with this generator
unchanged:

- **The content model**: components and component versions; modules (with
  `ROOT`); families (`pages/`, `partials/`, `images/`, `attachments/`,
  `examples/`); the standard directory set rooted at `antora.yml`; distributed
  component versions assembled from multiple repos/branches/start paths.
- **`antora.yml`** as the component-version descriptor: `name`, `version`
  (incl. `~` for versionless), `title`, `display_version`, `prerelease`,
  `nav`, `start_page`, `asciidoc.attributes`.
- **Resource IDs and xrefs**: the
  `version@component:module:family$path` coordinate syntax, family defaults
  per context, latest-version resolution when the version coordinate is
  omitted.
- **`nav.adoc`** navigation files (unordered lists of xrefs, registered in
  `antora.yml`, order = menu order).
- **URL construction**: `/<component>/<version>/<module>/<page>.html` with the
  established segment-dropping rules (ROOT component/module, versionless
  components), `_images/`/`_attachments/` family segments, and the
  latest-version symbolic segment options (`stable`/`current`, redirect
  strategies).
- **Version semantics**: the sorting rules (versionless → named → semver
  descending), "latest = first non-prerelease", prerelease identifiers.
- **Playbook concepts**: site keys, content sources with branch/tag patterns,
  start paths, edit-URL patterns, worktree support. The playbook will be our
  own schema (it must describe diff/coverage/preview configuration that Antora
  has no notion of), but it will accept-or-translate the core Antora playbook
  keys so existing playbooks migrate mechanically. *(Decided; see §12.)*

### Replaced

- **Runtime**: Node.js + Asciidoctor.js (Opal-transpiled Ruby) → one Rust
  binary using `asciidoc-parser`/`asciidoc-html5`.
- **Git**: isomorphic-git (pure-JS, slow, memory-hungry on large repos — the
  `fetch_concurrency`/`read_concurrency` knobs exist because of it) → `gix`
  (gitoxide), reading files from bare clones without checkouts, same cache
  model.
- **UI bundles**: remote-fetched Handlebars zips with a gulp toolchain →
  a built-in default theme compiled into the binary, overridable per-file by a
  local theme directory (the moral equivalent of Antora's
  `supplemental_files`, minus the fork-and-host-a-zip workflow). Templating
  via a Rust engine (minijinja; see §7 technology notes).
- **Extensions**: Antora's Node pipeline-event extensions → initially, *no*
  runtime plugin system. The workspace crates expose the pipeline as a library
  (like Antora's replaceable generator functions, but typed), so bespoke
  generators are Rust programs; a scripting/plugin story is deliberately
  deferred. AsciiDoc *syntax* extension points remain whatever
  `asciidoc-parser` offers.

### Antora pain points this project fixes by design

From community retrospectives and Antora's own tracker (notably
antora#540 "Support editor tooling and preview"):

1. **No watch mode / live preview / incremental build in core** — our §9.3 is
   a core subsystem, not an extension.
2. **The author-mode problem** — previewing unpushed, multi-repo changes in
   Antora requires a hand-maintained second playbook plus worktree gymnastics.
   `bokfell serve` treats "this worktree, uncommitted state" as a first-class
   source overlay, and the PR-diff mode (§9.1) makes "what did my branch
   change" a rendered artifact.
3. **Node.js install friction and supply-chain surface** — single binary.
4. **UI customization DX** — no forked zip bundles; a theme is files in a
   directory.
5. **No built-in search** — ship static search-index generation in core.
6. **Performance/memory on large multi-version sites** — native git, parallel
   conversion (rayon), incremental rebuilds.

## 6. Architecture: workspace layout

One repo, one Cargo workspace, publishable crates prefixed with the project
name (shown here as `bokfell-*`):

```
bokfell/            CLI binary: build, serve, coverage (planned: init)
bokfell-model/      playbook + antora.yml parsing; component/version/module/
                    family model; resource IDs; the ContentCatalog (virtual
                    files, out-paths, URLs); nav model
bokfell-aggregate/  content sources → virtual files: local dirs, worktree
                    overlays, gix-based bare clones + cache, branch/tag
                    pattern matching, origin metadata
bokfell-render/     catalog-aware conversion: deferred parse of all pages,
                    merged reference resolution (ReferenceResolver over the
                    ContentCatalog), asciidoc-html5 embedded rendering,
                    include resolution through the catalog
bokfell-theme/      minijinja templating, built-in default theme, theme-dir
                    overrides, page/site template model, nav/breadcrumb/
                    version-selector composition, syntect highlighting
                    of page code blocks
bokfell-diff/       AsciiDoc-aware structural diff (standalone value): block
                    alignment + classification, inline word-diff,
                    annotated-HTML emission
bokfell-coverage/   spec-coverage engine (RFC 0001): verifies! claim
                    scanning (syn), coverage-map sidecars, block-state
                    resolution, rollups, Codecov export; interim per-line
                    JSON reader kept for pre-computed data
bokfell-serve/      dev server: notify watcher, debounce, incremental rebuild
                    orchestration, HTTP + WebSocket livereload, edit API
                    (click-to-source, write-back)
bokfell-search/     static search index generation + client JS asset
```

### The pipeline

Mirrors Antora's stages, as typed functions over shared catalogs (each stage a
library API, so `serve` can re-run only what a change invalidates):

```
playbook ─► aggregate ─► classify ─► parse (deferred) ─► resolve xrefs ─► convert ─► compose ─► publish
              (git/fs)    ContentCatalog   all pages        site-wide          HTML     theme      out dir
                                            │                catalog            │        │
                                            └── nav build ◄──────────────┘        ├─ redirects, sitemap,
                                                                                  │  404, search index
                                                                                  └─ diff + coverage views
```

The parse/resolve split uses `asciidoc-parser`'s two-phase API (§8) so
cross-page references resolve against the whole site before any page renders.
Conversion is sequential today; parallelizing it per page with rayon is
planned but not implemented.

## 7. What we take from Zola

Zola is not an architectural template — it is single-repo,
Markdown/CommonMark, unversioned — but it is the best existing evidence that a
one-binary Rust SSG with fast serve/reload works. Findings from a source
review of Zola master (v0.23.4 era) and the v0.21.0 tag:

- **The serve/livereload stack ports directly** (Zola's most reusable
  subsystem, `src/cmd/serve.rs` + `src/fs_utils.rs`): `notify-debouncer-full`
  file watching (default 1 s debounce, per-root Required/Optional watch
  modes), an event-filtering layer full of hard-won per-platform/per-editor
  cases (atomic saves, temp files, rename-event zoo), an embedded axum server
  with a WebSocket endpoint hand-speaking the LiveReload protocol to an
  embedded `livereload.js` (itself MIT), a broadcast channel fanning reloads
  to all clients, CSS hot-swap without full reload, and a middleware that
  injects a build-error overlay into served pages so errors surface in the
  browser. Rendered output is served **memory-first** (a path→String map)
  with disk fallback for static assets.
- **Rebuild classification, and its cautionary tale.** Zola bins changes by
  path (content / templates / sass / static / config) and handles each
  differently — but a *content* change still rebuilds the whole site by
  default, because its opt-in partial mode (`--fast`) is unsound: without
  dependency tracking, section listings, backlinks, and search indexes go
  stale (their issue #757), and one template that leaks into the markdown
  phase forces a hardcoded full-rebuild list (#2940). The lesson for
  `bokfell-serve`: "fast full rebuild + cheap special cases" is a defensible
  v1, and *correct* partial rebuilds require the real dependency graph — 
  which our ContentCatalog (includes, xrefs, images per page) exists to
  provide.
- **Within-build performance techniques**: rayon `par_iter` over parse,
  convert, and a flat render-job queue; pre-serializing shared template
  context once per build (Zola's `RenderCache`) instead of per page.
- **Internal link validation**: collect internal links + heading anchors
  during rendering, then validate in one pass with warn-vs-error levels —
  exactly the shape site-wide xref/anchor validation should take.
- **Anchor/slug policy**: three-way slugify strategy, duplicate-anchor
  suffixing, explicit-id overrides — policies to mirror (Asciidoctor
  compatibility permitting), not code to port.
- **Search**: build-time static index (elasticlunr-rs, plus a trivially
  reimplementable Fuse.js JSON format), HTML cleaned to text via ammonia
  with `script`/`style`/`pre` content dropped. The shape (static index +
  small client JS) is right; the format is an open evaluation (§12).
- **What does not transfer**: the markdown pipeline is an 895-line
  pulldown-cmark event-stream rewriter (an AST-based AsciiDoc pipeline
  should avoid, not port, its sentinel/regex hacks); the content model
  assumes Zola's filesystem conventions; serve state lives in global statics
  (a site generator that aggregates many repos should own its state); and
  Zola's component crates are unpublished, so reuse means vendoring, not
  `cargo add`.

**License note — important.** Zola relicensed from MIT to **EUPL-1.2
(copyleft)** effective v0.22.0 (January 2026). Code may **not** be copied
from Zola master into this `MIT OR Apache-2.0` project. The v0.21.0 tag and
earlier remain MIT — but v0.21's serve stack is the older two-port
hyper + `ws` design. Practical rule: learn the architecture from master and
reimplement, borrow code (with attribution) only from ≤ v0.21.0. The
relicensing also covers `giallo` (EUPL-1.2 on crates.io), which rules it
out even as a dependency; it does **not** extend to Tera (still MIT through
2.3.0, 2026-08) or to the MIT `livereload.js` client Zola embeds. See
CLAUDE.md's license-boundaries section, which restates these rules for
contributors.

**Technology choices** (initial; each is a workspace-level decision recorded
here, revisited only with evidence):

| Concern | Choice | Rationale |
|---|---|---|
| Git | `gix` | Native-speed bare clones/reads, pure Rust, active; avoids shelling out to git |
| Templates | `minijinja` (decided at M0) | Both minijinja and Tera 2 are maintained Jinja2-family engines in 2026. minijinja wins on a years-stable API, minimal dependencies, and Apache-2.0 licensing clarity; Tera 2's components feature is attractive but its 2.x API stabilized only weeks before M0. Revisit only with concrete evidence of a limitation |
| Watcher | `notify-debouncer-full` (`notify`) | Ecosystem standard (Zola, cargo-watch); Zola's event-filtering layer maps the platform quirks to copy |
| HTTP/WS | `axum` (dev server only) | What Zola converged on for serve+WS on one port; only `bokfell-serve` depends on it |
| Highlighting | `syntect` | Build-time, no client JS. Used for code blocks on pages, as the theme composes them, and for the test sources the coverage overlay inlines. Languages without a grammar in `syntect`'s default set (AsciiDoc, TOML and TypeScript, for example) stay plain. `giallo` (the TextMate-grammar highlighter Zola moved to in 0.22) was evaluated and ruled out: it is EUPL-1.2 (verified on crates.io, 2026-09), incompatible as a dependency of this MIT OR Apache-2.0 project |
| Parallelism | `rayon` (planned, not yet a dependency) | Per-page conversion, matches Zola's model |
| Diff primitives | `similar` | Word/line diffs for changed inline content |

## 8. Relationship to `asciidoc-parser` / `asciidoc-html5` (verified seams)

The generator consumes the two existing crates through APIs that already
exist — first verified against `asciidoc-parser` 0.31.0 and `asciidoc-html5`
0.2.0, the releases that landed the parser's **inline AST**, and updated
2026-12-27 for the versions in use now, **0.37.2** and **0.6.1**. The parser
builds a structured inline tree per block (`Content::inlines`, nodes
implementing `HasSpan`) and folds it to HTML at parse time through the
`InlineRenderer` trait (default `HtmlInlineRenderer`), caching the result
(`IsBlock::rendered_content`); the html5
crate still consumes only the folded HTML, so the embed path is unchanged
in shape.

- **Two-phase parse and site-wide reference resolution**:
  `Parser::parse_deferred` +
  `Document::resolve_references(resolver, renderer)`, where
  `ReferenceResolver` is a public trait (`ResolutionContext` carries the
  raw target, provided text, and the parser-derived path destination) and
  path-bearing xref targets (`other-page.adoc#frag`) are deliberately left
  to a custom resolver. `bokfell-render` implements `ReferenceResolver`
  over the ContentCatalog, binding the "from page" context per document and
  translating resource IDs into site URLs — Antora-style xrefs with no
  upstream changes.
- **Catalog-backed includes — no upstream hook needed**: the parser's
  `IncludeFileHandler::resolve_target(context)`
  receives every `include::` target and returns content, so a
  catalog-backed handler serves `partial$`/`example$` resource IDs (and
  content read from bare git repos) today. The plan previously flagged this
  as a likely upstream ask; the trait already suffices.
- **Catalog-backed images**: `Options::image_target_resolver`
  (`asciidoc-html5` 0.6.1,
  [asciidoc-html5#496](https://github.com/asciidoc-rs/asciidoc-html5/issues/496))
  maps each image target to a URL, so `bokfell-render` resolves image
  resource IDs through the ContentCatalog, as Antora does.
- **Embedded rendering**: `asciidoc_html5::convert_document*` with
  `Options::standalone(false)` produces body-only HTML for the theme layer, exactly as
  Antora composes Asciidoctor's embeddable output into Handlebars layouts.
- **Always-on source maps, now inline-deep**: every block carries a `Span`
  (line/col/byte offset), `Document::source_map().original_file_and_line()`
  translates through includes, and every *inline node* carries a span
  too. The map marks lines from included files (`SourceLine::included`) and
  names the page itself only by its *base name*, so `bokfell-render` keeps
  the page's real path alongside. This powers diff anchoring (§9.1), coverage line→block
  mapping (§9.2), and click-to-source editing (§9.3) — at finer than block
  granularity where it matters.
- **Catalogs**: `Document::catalog()` (ids, reftexts, footnotes; images/links
  with `catalog_assets`) feeds the site catalog, asset validation, and search
  extraction.
- **Seam closed**: `asciidoc-html5` 0.2.1 shipped the deferred-load seam
  (now `load_deferred_with(source, &Options) -> Document`; the returned
  document owns its source and keeps its options) proposed in
  [asciidoc-html5#330](https://github.com/asciidoc-rs/asciidoc-html5/issues/330),
  and 0.2.2 added the missing hook
  ([asciidoc-html5#337](https://github.com/asciidoc-rs/asciidoc-html5/issues/337)):
  `Options` now carries a custom `IncludeFileHandler`, so `bokfell-render`
  builds one `Options` per page (safe mode, attribute overrides, the
  catalog include handler, `input_file`, embedded output,
  `source_locations`) and loads through `load_deferred_with` — gaining
  `Options::apply`'s full seeding. 0.2.2's opt-in `data-source-line`
  annotations
  ([asciidoc-html5#339](https://github.com/asciidoc-rs/asciidoc-html5/issues/339))
  also make the overlay block pairing exact: the client anchors each
  overlay block by its source line, with the shared-walk count pairing
  kept as a fallback.

Renderer completeness is tracked upstream and is not a blocker: unsupported
constructs render as visible `<!-- unsupported -->` comments, and the
first dogfood target (`asciidoc-html5`'s `docs/`) already restricts itself to
supported constructs.

## 9. The three differentiators

### 9.1 Version and PR diffs

*What changed between 1.3 and 1.4 of this spec? What does this PR change?*

- **Comparison sources.** The generator already builds N versions of each
  component (from branches/tags); diffing needs only pairing logic:
  adjacent published versions (`1.4` vs `1.3`), any user-selected pair, or —
  for PR/preview mode — the same component version aggregated twice (base ref
  vs head ref/worktree).
- **Diff model.** Diff at the *block* level using the parse tree, not raw text
  lines: align blocks between the two documents (by stable id where present,
  then by section path + similarity of source spans/content hashes, LCS over
  the block sequence), classify each as unchanged/added/removed/moved/edited.
  For edited blocks, descend into the **inline AST** (`Content::inlines`,
  available since `asciidoc-parser` 0.31.0): align inline nodes, word-diff
  changed text runs (`similar`), and emit `<ins>`/`<del>` annotations —
  with each change traceable to exact source spans, since inline nodes
  implement `HasSpan`. (The pre-0.31 fallback — word-diffing the rendered
  HTML's text content — is no longer needed.)
- **Presentation.** Three artifacts per component-version pair: (a) a
  per-page diff view (toggle on the normal page: change bars in the gutter,
  ins/del highlighting, "jump to next change"); (b) a per-version "what
  changed" index listing added/removed/edited pages (nav-aware); (c) for PR
  mode, a self-contained preview site where every page carries its diff
  toggle — the reviewable artifact for documentation PRs, publishable from CI.
- **Placement.** `bokfell-diff` is generator-independent (two `Document`s +
  their sources in, change model + annotated HTML out) so it can later back an
  `adoc diff` CLI feature; `bokfell` wires it to version pairs and git refs.

### 9.2 Spec coverage ("what is tested / known good")

Generalizes the SDD workflow already used here and in `asciidoc-parser`.
**The data contract below is superseded by
[RFC 0001](docs/modules/rfcs/pages/0001-spec-coverage.adoc)** (second
generation, implemented 2026-09-13), which separates the two facts the
interim markers conflated:

- **Claims** live in test code, free-floating: any test function, in any
  file, crate, or repository, claims specific blocks of a spec page by
  quoting an excerpt inside a no-op `verifies!` marker. A `syn`-based
  static scan of the configured test roots finds them.
- **Classification** lives with the implementation in a reviewed per-page
  sidecar (the coverage map, `spec-map/<page path>.toml`): non-normative,
  out-of-scope (with a reason), planned (with a tracking link);
  structural heuristics default the rest.
- **The unit of coverage is the block** — the same overlay block walk the
  diff and edit features use — and every block resolves to exactly one of
  six states (`verified`, `planned`, `uncovered`, `unclassified`,
  `out-of-scope`, `non-normative`). Line ranges are derived from the
  source map for the Codecov export (`bokfell coverage report --format
  codecov`), which keeps the interim tools' CI uploads unchanged.
- **Presentation.** (a) A per-page overlay toggle with the five-state
  palette and a per-block detail panel (state, reason or ticket) that
  inlines each verifying test function — highlighted at build time with
  `syntect`, claim lines marked — with a "go to test" link (a templated
  repository URL) or the §9.3 edit round-trip in `serve` for locally
  sourced tests; (b) per-page
  and per-component rollups; (c) the site-wide `/coverage.html` dashboard
  with stacked bars and out-of-scope shown beside them; (d) optional
  page-status front-matter (draft/reviewed/known-good) folded into the
  same display remains an idea, not implemented.

The interim contract — `sdd`-style Codecov JSON keyed by spec-file path,
projected onto blocks through the source map — is still read for
pre-computed data (a content source's `coverage:` files), so existing
uploads keep working during migration.
- This is also the honest answer to "is this documentation trustworthy?" — a
  site can *show* that a claim is verified against the implementation, which
  no mainstream doc generator does.

### 9.3 Live preview and editing

- **Baseline (Zola-class).** `bokfell serve`: build into memory/temp dir, watch
  all aggregated *local* sources (worktrees, theme dir, playbook), debounce,
  classify the change (page content / partial / nav / antora.yml / theme /
  static asset), invalidate via the dependency graph the ContentCatalog
  already implies (page → includes, xref targets, images; template → all
  composed pages but no re-conversion), rebuild only that, push reload over
  WebSocket. Remote git sources stay cached — watch applies to local overlays.
- **Author mode done right.** The serve playbook overlay maps a remote source
  to a local worktree (`--local url=path`), including uncommitted state, so
  multi-repo preview needs no second playbook. Combined with §9.1's PR mode:
  `bokfell serve --diff base=main` gives a live-updating view of *exactly what
  your edits change*.
- **Editing round-trip.** The dev server exposes a small edit API: every
  rendered block carries its source location (file:line via span + include
  translation; inline nodes carry spans too since `asciidoc-parser` 0.31.0,
  so finer targets are available), the page chrome offers "edit this
  block", which opens the
  user's `$EDITOR`/IDE at that location (`vscode://file/...`-style deep links
  and a plain endpoint) — the watcher completes the loop. An optional
  in-browser plain-text editor pane (edit the page's AsciiDoc, save through
  the API, preview updates live, with scroll-sync via source maps) is the
  stretch goal; rich-text editing is out of scope (§2).

## 10. Milestones

Ordered to dogfood early and keep every milestone shippable:

- **M0 — Bootstrap.** New repo, workspace skeleton, CI mirroring
  `asciidoc-html5`'s conventions (fmt/clippy/test gates, conventional
  commits), MSRV aligned with `asciidoc-parser`.
  *Done — this repository.*
- **M1 — Single-component build.** Local-directory source → ContentCatalog →
  deferred parse + site-wide xref resolution → embedded render → default
  theme → static site with nav, start page, 404. **Exit criterion: builds
  `asciidoc-html5`'s `docs/` component and replaces its
  `antora-playbook-local.yml`/npm toolchain for local preview.**
  *Core done (2026-09-06): `bokfell build` renders that component's 37
  pages with resolved cross-module xrefs, catalog includes, per-page
  navigation, and the default theme. The 404 page followed on 2026-12-27;
  remaining inside M1's umbrella: richer nav labels (formatted text).*
- **M2 — Serve + live reload.** Watcher, change classification, incremental
  recompose vs re-render, WebSocket reload. Exit: sub-second edit→reload on
  the dogfood site.
  *Core done (2026-09-06): `bokfell serve` watches sources/playbook/theme
  and rebuilds the dogfood site whole in ~150 ms (well under the exit
  criterion), pushing reloads over a WebSocket; change classification and
  dependency-tracked partial rebuilds remain as the optimization slot
  behind the `SiteBuilder` seam.*
- **M3 — Multi-repo, multi-version.** gix aggregation with cache, branch/tag
  patterns, worktree overlays, version sorting/latest/prerelease, version
  selector UI, redirects, sitemap, edit links. Exit: an aggregated
  asciidoc-rs site (parser + html5 + generator docs) with at least two
  versions of one component.
  *Core done (2026-09-06): git content sources via gix (bare cache clones,
  ref patterns with glob/negation/`HEAD`, commit-keyed tree exports),
  refname-derived versions, the Antora version sort/latest rules, and the
  page-version selector — demonstrated by building two versions of the
  asciidoc-html5 docs component straight from its repository. `site.url`,
  canonical links, the sitemap, edit links, page aliases with
  redirects, component start pages, and multiple start paths followed on
  2026-12-27. Still inside M3's umbrella: worktree overlays for serve and
  remote-auth polish.*
- **M4 — Coverage overlays.** Coverage format + reader, `bokfell coverage`
  scanner (ported/generalized `sdd`), per-page overlay + rollups + dashboard.
  Exit: the dogfood site displays live verification status for these repos'
  docs against their test suites.
  *Core done (2026-09-06): `bokfell-coverage` ingests the `sdd` tool's
  Codecov-style per-line JSON (playbook `coverage:` files per source),
  projects line statuses onto each page's blocks through the parser's
  source map (include-origin blocks excluded), and the theme renders a
  per-page verified-percentage badge, a click-to-toggle block-shading
  overlay (server AST walk and client DOM walk over one shared
  context/selector table; a count mismatch disables the overlay for that
  page rather than mis-shading), and a site-wide `/coverage.html`
  dashboard — verified against the real `sdd` output for all 37 dogfood
  pages, every one pairing exactly.*
  *Second generation done (2026-09-13, RFC 0001): `bokfell coverage
  scan|report|lint` over the playbook's `coverage.scan` repositories
  (local worktrees or git refs via the aggregator), `syn`-scanned
  `verifies!` claims resolved per version by exact whitespace-normalized
  excerpt, TOML coverage maps with the six-state precedence rules and
  hard errors for drift, ambiguity, and contradictions, a block-level
  database that `build`/`serve` consume directly, the five-state overlay
  with per-block detail and click-through, the stacked-bar dashboard, and
  the Codecov projection. Dogfooded on this repository: `bokfell.yml`
  builds the `docs/` component and measures RFC 0001 against claims in
  four workspace crates, gated in CI. Still inside M4's umbrella: the §9
  migration of the interim `asciidoc-parser`/`asciidoc-html5` marker
  corpus ([bokfell#11](https://github.com/asciidoc-rs/bokfell/issues/11)),
  `lint`'s closed-ticket check for planned entries (needs
  a network call), and list-item granularity (a list is one block today,
  matching the overlay walk).*
- **M5 — Diff views.** `bokfell-diff` engine, version-pair pages, "what
  changed" index, PR preview mode (base vs head), CI recipe. Exit: a PR
  against a docs repo produces a browsable diff-highlighted preview site.
  *Core done (2026-09-07): `bokfell-diff` aligns two block sequences
  (Patience LCS over identical blocks, then same-kind similarity pairing
  of replaced runs into edits) and emits word-level `<ins>`/`<del>` HTML
  via `similar`; the pipeline diffs every versioned page against its
  previous component version by default, or — `--diff-base <ref>` on
  build/serve — against the same sources aggregated at a base git ref
  (directory sources resolve through their enclosing repository, so a
  dirty working tree previews against `main` like a PR). Pages that
  changed get a "Changed since X" badge toggling an added/edited block
  overlay (same shared-walk pairing as coverage, riding one combined
  payload and client script), each edited block opens its word diff on
  click, and a site-wide `whats-changed.html` index lists changed and new
  pages. Still inside M5's umbrella: removed-page listing in the index,
  section-title diffs (heading lines are not overlay blocks), a moved
  classification, the CI recipe, and per-version-pair index pages.*
- **M6 — Edit round-trip.** Edit API, click-to-source with editor deep links,
  scroll-sync; optional in-browser source pane. Exit: §9.3 loop demoable
  end-to-end.
  *Core done (2026-09-07): every rendered block traces to its source file
  and line (source-map translation, include targets resolved back through
  the catalog), `bokfell serve` shows a per-block edit button that POSTs
  to `/__bokfell/edit`, and the server launches the configured editor at
  that exact location (`--editor` template > `$BOKFELL_EDITOR` >
  `code --goto`; the endpoint only opens files the current build declared
  editable). Saving in the editor hits the watcher, which rebuilds and
  livereloads — the full §9.3 loop, demoed end-to-end. Still inside M6's
  umbrella: the in-browser source pane with scroll-sync, per-inline-node
  targets, and the `--local url=path` author-mode overlay.*
- **M7 — Search + polish → 0.1.** Static search index + UI, theme override
  docs, published crates + release binaries, migration guide from Antora.
  *Search done (2026-09-07), resolving §12's open format question in
  favor of a small custom JSON index: `bokfell-search` extracts each
  page's text from the rendered HTML (tag stripper, entity decoding),
  the build emits `_/search-index.json`, and the theme's header box
  lazy-loads it and scores entries with plain token matching — no index
  library on either side. Polish also done (2026-09-07): the Antora
  migration guide (`docs/MIGRATING-FROM-ANTORA.md`), theme override docs
  (`docs/THEMING.md`), crates.io publish readiness (publish flags
  flipped, keywords/categories, `RELEASING.md` with the dependency-order
  publish sequence), and a tag-triggered release workflow building
  `bokfell` binaries for Linux/macOS/Windows with checksums.
  Section-level search entries done (2026-09-11): each page indexes a
  lead entry plus one anchored entry per section heading, so results
  land on the matching section; section results show their parent page
  for context. Page navigation done (2026-12-27): breadcrumbs, previous and
  next links (`page-pagination`), and on-page contents in the default theme.
  Release automation done (2026-12-27): release-plz
  keeps a release PR with the changelog, and merging it publishes through
  crates.io trusted publishing (`RELEASING.md`). Still inside M7's umbrella:
  the first `cargo publish` of each crate, which trusted publishing can't do
  (a maintainer act needing a crates.io token).*

Coverage (M4) deliberately precedes diff (M5): its data pipeline is simpler,
the `sdd` seed exists, and it exercises the source-map plumbing diff also
needs.

## 11. Risks

- ~~Include resolution through the catalog may need an upstream hook~~ —
  resolved: verified against `asciidoc-parser` 0.31.0, the existing
  `IncludeFileHandler` trait suffices (§8).
- **Renderer gaps**: any Antora-compatible corpus will hit constructs
  `asciidoc-html5` doesn't render yet; mitigated by the visible-comment
  fallback, the dogfood-first milestone order, and upstream parity work
  continuing in parallel.
- **Block alignment quality** in `bokfell-diff` (movement vs edit ambiguity) is
  an open-ended tuning problem; contained by shipping per-page diffs before
  cross-page/moved-content detection.
- **gix API churn**: gitoxide is active but younger than libgit2; contained in
  `bokfell-aggregate` behind a narrow trait, with `git` CLI fallback as an
  escape hatch if needed.
- **Scope creep in the editor** (§9.3): the milestone gates it behind
  click-to-source; the in-browser pane ships only if the edit API proves out.

## 12. Decisions and open questions

**Decided** (2026-09-05):

1. **Name** — `bokfell` (§3).
2. **Antora playbook compatibility** — Bokfell defines its own playbook
   schema with a documented mapping from Antora's keys (and possibly a
   `bokfell init --from-antora` translator), rather than reading Antora
   playbooks directly. Full compatibility would drag in UI-bundle and
   extension keys the project intentionally doesn't honor.
   Repository-side formats (`antora.yml`, `nav.adoc`, the module layout,
   resource IDs) remain Antora-compatible per §5.
3. **Repo creation** — `asciidoc-rs/bokfell` exists and is bootstrapped;
   this document now lives here (the copy in `asciidoc-html5` was removed).
4. **Theme engine** — `minijinja` (see §7 table; decided 2026-09-06 at the
   M0 decision point).
5. **Baseline crate versions** — `asciidoc-parser` 0.37.2 and
   `asciidoc-html5` 0.6.1 (§8, updated 2026-12-27; M1 was built against
   0.31.0 and 0.2.0, the inline-AST releases). Both need Rust 1.97, which
   sets Bokfell's MSRV.

**Open:**

1. ~~**Search index tech**~~ — resolved at M7: a small custom JSON format
   (per-page `{title, url, text}` entries, plain token scoring in the
   theme's client script); see `bokfell-search`.
