# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0](https://github.com/asciidoc-rs/bokfell/releases/tag/v0.1.0)
_27 December 2026_

### Added

* *(render)* Resolve image resource IDs through the catalog ([#62](https://github.com/asciidoc-rs/bokfell/pull/62))
* *(theme)* Add breadcrumbs, previous/next links, and on-page contents ([#58](https://github.com/asciidoc-rs/bokfell/pull/58))
* *(theme)* Highlight code blocks on pages ([#59](https://github.com/asciidoc-rs/bokfell/pull/59))
* Add page aliases, component start pages, and several start paths ([#57](https://github.com/asciidoc-rs/bokfell/pull/57))
* Add "Edit this page" links and the description meta tag ([#56](https://github.com/asciidoc-rs/bokfell/pull/56))
* Add site.url, canonical links, a sitemap, and a 404 page ([#54](https://github.com/asciidoc-rs/bokfell/pull/54))
* *(cli)* Add an option to fail the build on warnings ([#51](https://github.com/asciidoc-rs/bokfell/pull/51))
* *(coverage)* Implement the RFC 0001 spec-coverage engine ([#12](https://github.com/asciidoc-rs/bokfell/pull/12))
* *(search)* Index pages at section level with anchored results ([#8](https://github.com/asciidoc-rs/bokfell/pull/8))
* Add static site search (M7 core) ([#6](https://github.com/asciidoc-rs/bokfell/pull/6))
* Add the edit round-trip: block sources, edit API, click-to-source (M6 core) ([#4](https://github.com/asciidoc-rs/bokfell/pull/4))
* Add diff views, what-changed index, and PR preview mode (M5 core) ([#3](https://github.com/asciidoc-rs/bokfell/pull/3))
* Add spec-coverage overlays, badges, and dashboard (M4 core)
* Add git content sources and multi-version components (M3 core) ([#1](https://github.com/asciidoc-rs/bokfell/pull/1))
* Add the M2 dev server with file watching and live reload
* Implement the M1 single-component build pipeline
* Bootstrap the Bokfell workspace (M0)

### Documented

* *(rfc)* Propose coverage targets beyond AsciiDoc ([#14](https://github.com/asciidoc-rs/bokfell/pull/14))
* Revise the plan for the inline-AST parser releases

### Fixed

* *(aggregate)* Refresh cached remotes on --fetch again ([#60](https://github.com/asciidoc-rs/bokfell/pull/60))
* Resolve links and set page attributes the way Antora does ([#41](https://github.com/asciidoc-rs/bokfell/pull/41))
* Match Antora's rules for which files are published ([#40](https://github.com/asciidoc-rs/bokfell/pull/40))
* Scope coverage per source and guard the dashboard URL
* Use checked_div for coverage percentages

### Updated dependencies

* *(deps)* [**breaking**] Move to asciidoc-parser 0.37, asciidoc-html5 0.6, and Rust 1.97 ([#39](https://github.com/asciidoc-rs/bokfell/pull/39))
* Adopt asciidoc-html5 0.2.2: Options seam and exact overlay anchors ([#5](https://github.com/asciidoc-rs/bokfell/pull/5))
* *(deps)* Bump gix from 0.87.1 to 0.91.0 ([#55](https://github.com/asciidoc-rs/bokfell/pull/55))
* *(deps)* Bump syn from 2.0.119 to 3.0.10 ([#29](https://github.com/asciidoc-rs/bokfell/pull/29))
* *(deps)* Bump similar from 2.7.0 to 3.2.1 ([#27](https://github.com/asciidoc-rs/bokfell/pull/27))
* Bump asciidoc-html5 to 0.2.1 and track the load_deferred seam
* *(deps)* Bump notify-debouncer-full from 0.7.0 to 0.8.0 ([#24](https://github.com/asciidoc-rs/bokfell/pull/24))
* *(deps)* Bump minijinja from 2.24.0 to 3.1.0 ([#28](https://github.com/asciidoc-rs/bokfell/pull/28))
