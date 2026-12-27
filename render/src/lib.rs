//! Catalog-aware AsciiDoc conversion for the Bokfell documentation site
//! generator.
//!
//! The render pipeline turns a scanned [`ContentCatalog`] into embedded
//! HTML per page plus navigation trees, in three phases (PLAN.md §6, §8):
//!
//! 1. **Deferred parse** of every page with a per-page configured parser (safe
//!    mode, attribute seeds, catalog-backed includes).
//! 2. **Site-wide reference resolution**: each page's references resolve
//!    against a snapshot index of every page ([`Document::resolve_references`]
//!    with a [`PageResolver`]).
//! 3. **Embedded rendering** through `asciidoc-html5` (`convert_document`,
//!    body-only output for the theme layer).
//!
//! [`Document::resolve_references`]: asciidoc_parser::Document::resolve_references

mod aliases;
mod blockmap;
mod includes;
mod inline_text;
mod navbuild;
mod resolver;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub use aliases::PageAlias;
use asciidoc_parser::{parser::HtmlInlineRenderer, warnings::WarningSeverity, SafeMode};
pub use blockmap::client_selector as overlay_client_selector;
use bokfell_coverage::{CoverageDatabase, CoverageScope, MeasuredPage, PageCoverage, SpecBlock};
use bokfell_diff::{diff_blocks, BlockChange};
use bokfell_model::{
    relative_url, Component, ContentCatalog, Coords, Family, NavTree, ResourceRef, VirtualFile,
};
pub use resolver::{PageInfo, PageResolver, SiteIndex};

/// Errors from the render pipeline.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// A source file could not be read.
    #[error("cannot read {path}: {source}")]
    Io {
        /// The file being read.
        path: String,
        /// The underlying I/O error.
        source: std::io::Error,
    },

    /// A page's component is not registered in the catalog.
    #[error("page {0} belongs to unknown component")]
    UnknownComponent(String),

    /// A page claims an alias that is a page or another alias.
    #[error("{page} cannot have the alias {alias}: it already leads to {taken_by}")]
    AliasTaken {
        /// The page claiming the alias.
        page: String,
        /// The alias.
        alias: String,
        /// The page that has the alias's coordinates or claimed it before.
        taken_by: String,
    },
}

/// The site-root-relative URL of the page for missing URLs: static hosts
/// look for it under this name, and serve it at whatever URL was requested.
pub const NOT_FOUND_URL: &str = "404.html";

/// One rendered page.
#[derive(Debug)]
pub struct RenderedPage {
    /// The page's coordinates.
    pub coords: Coords,
    /// Site-root-relative URL.
    pub url: String,
    /// The page title as rendered inline HTML (for the `<h1>`).
    pub title_html: Option<String>,
    /// The page title as plain text (for `<title>` and labels).
    pub title_text: Option<String>,
    /// The page's label in navigation, as plain text: its `navtitle`
    /// attribute, else its title.
    pub nav_text: Option<String>,
    /// The page's `description` attribute, as plain text.
    pub description: Option<String>,
    /// The `page-pagination` attribute, when set (it is often empty).
    pub pagination: Option<String>,
    /// Nested `<ul>` lists that link to the page's sections, as deep as
    /// `page-toclevels` says. `None` when there are no sections to list.
    pub toc_html: Option<String>,
    /// The `page-toctitle` attribute, when set: the heading for `toc_html`.
    pub toc_title: Option<String>,
    /// The web page to edit the source file on, when known.
    pub edit_url: Option<String>,
    /// The embedded (body-only) HTML contents.
    pub contents: String,
    /// Human-readable warnings collected while rendering this page.
    pub warnings: Vec<String>,
    /// Spec coverage of this page, when coverage data was supplied and
    /// covers it (PLAN.md §9.2).
    pub coverage: Option<PageCoverage>,
    /// What changed on this page relative to its diff base, when diffing
    /// was configured and a base exists (PLAN.md §9.1).
    pub diff: Option<PageDiff>,
    /// Per overlay block, the source file and 1-based line the block
    /// starts at — the click-to-source targets for the edit round-trip
    /// (PLAN.md §9.3). `None` for a block whose origin can't be traced
    /// to a file.
    pub block_sources: Vec<Option<(PathBuf, usize)>>,
    /// Per overlay block, the 1-based *preprocessed* line its span starts
    /// at — the value the rendered container's `data-source-line`
    /// attribute carries, letting the client anchor overlays exactly.
    pub block_lines: Vec<u32>,
}

/// One page's changes relative to its diff base (the previous component
/// version, or the base catalog in PR-preview mode).
#[derive(Clone, Debug)]
pub struct PageDiff {
    /// What the page was compared against (a version label, or the base
    /// ref name in PR mode).
    pub base_label: String,
    /// The page does not exist in the base at all.
    pub new_page: bool,
    /// Count of added blocks.
    pub added: usize,
    /// Count of removed blocks (present in the base only).
    pub removed: usize,
    /// Count of edited blocks.
    pub edited: usize,
    /// Per-block changes in document order (the overlay-block walk of the
    /// *new* document).
    pub blocks: Vec<PageBlockChange>,
}

impl PageDiff {
    /// Whether anything changed relative to the base.
    pub fn is_changed(&self) -> bool {
        self.new_page || self.added + self.removed + self.edited > 0
    }
}

/// One rendered block's change relative to the diff base.
#[derive(Clone, Debug)]
pub enum PageBlockChange {
    /// Identical in the base.
    Unchanged,
    /// Not present in the base.
    Added,
    /// Present in the base with different content.
    Edited {
        /// The block's source with word-level `<del>`/`<ins>` markers
        /// (HTML-escaped).
        diff_html: String,
    },
}

/// What pages are diffed against (PLAN.md §9.1).
pub enum DiffBase {
    /// Each versioned page diffs against the previous version of its
    /// component (Antora version order); the oldest version has no diff.
    PreviousVersion,
    /// Every page diffs against the page with the same coordinates in a
    /// separate base catalog — PR preview mode (base ref vs head).
    Catalog {
        /// A pipeline over the base content (typically the same sources
        /// aggregated at the base ref).
        pipeline: Box<Pipeline>,
        /// The label pages report as their base (e.g. the base ref name).
        label: String,
    },
}

/// The result of rendering a whole site.
#[derive(Debug)]
pub struct RenderedSite {
    /// Every rendered page.
    pub pages: Vec<RenderedPage>,
    /// One navigation tree per component *version*, in catalog order,
    /// keyed by `(component name, version)`.
    pub navs: Vec<((String, Option<String>), NavTree)>,
    /// Human-readable warnings about the navigation files, each naming its
    /// file.
    pub nav_warnings: Vec<String>,
    /// Every page alias, each at a URL no page has.
    pub aliases: Vec<PageAlias>,
    /// Human-readable warnings about the component versions' start pages.
    pub start_page_warnings: Vec<String>,
    /// The position in `pages` that each page's or alias's coordinates lead
    /// to.
    positions: HashMap<Coords, usize>,
}

impl RenderedSite {
    /// The page at `coords`, or the one an alias there leads to.
    pub fn page(&self, coords: &Coords) -> Option<&RenderedPage> {
        self.positions.get(coords).map(|&i| &self.pages[i])
    }
}

/// The render pipeline over one content catalog.
pub struct Pipeline {
    catalog: Arc<ContentCatalog>,
    site_attrs: Vec<(String, Option<String>)>,
    coverage: Vec<CoverageScope>,
    database: Option<Arc<CoverageDatabase>>,
    diff_base: Option<DiffBase>,
    root_path: String,
}

struct ParsedPage {
    coords: Coords,
    url: String,
    /// The parser's `primary_file_name` for this page — the name the
    /// source map reports for the page's own (top-level) lines. This is
    /// only the *base name* of the path `Options::input_file` was given,
    /// so it identifies the page within its own source map but can't
    /// locate the file; use `src_path` for that.
    primary_file_name: String,
    /// The page's source file, as an absolute path where possible.
    src_path: PathBuf,
    edit_url: Option<String>,
    document: asciidoc_html5::Document,
    warnings: Vec<String>,
}

/// The name `Options::input_file` will register as the parser's primary
/// file name — the path's base name — mirrored here so source-map origins
/// compare equal.
fn primary_name_for(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The path click-to-source reports for a page: canonicalized, falling back
/// to an absolutized or verbatim one.
fn absolute_source_path(path: &Path) -> PathBuf {
    path.canonicalize()
        .ok()
        .or_else(|| std::env::current_dir().ok().map(|cwd| cwd.join(path)))
        .unwrap_or_else(|| path.to_path_buf())
}

impl Pipeline {
    /// Creates a pipeline over `catalog`, seeding every page with the
    /// site-wide attributes. `(name, None)` entries (unset seeds) are
    /// skipped for now.
    pub fn new(catalog: ContentCatalog, site_attrs: Vec<(String, Option<String>)>) -> Self {
        Pipeline {
            catalog: Arc::new(catalog),
            site_attrs,
            coverage: Vec::new(),
            database: None,
            diff_base: None,
            root_path: "/".to_string(),
        }
    }

    /// Sets the path the site is served under, with a trailing slash
    /// (default `/`). The page at [`NOT_FOUND_URL`] links from it.
    pub fn with_root_path(mut self, root_path: String) -> Self {
        self.root_path = root_path;
        self
    }

    /// The path to link from on the page at `url`, when that page is served
    /// at other URLs too, so that relative links would break.
    fn link_root(&self, url: &str) -> Option<&str> {
        (url == NOT_FOUND_URL).then_some(self.root_path.as_str())
    }

    /// Configures page diffing (PLAN.md §9.1). Pages with a base get a
    /// [`PageDiff`] on their [`RenderedPage`].
    pub fn with_diff(mut self, base: DiffBase) -> Self {
        self.diff_base = Some(base);
        self
    }

    /// Supplies pre-computed per-line spec-coverage data (PLAN.md §9.2's
    /// interim format), one scope per content source: a page reads only
    /// the scopes that cover its own component version, first hit wins.
    /// A resolved [`CoverageDatabase`] record for the page takes
    /// precedence.
    pub fn with_coverage(mut self, coverage: Vec<CoverageScope>) -> Self {
        self.coverage = coverage;
        self
    }

    /// Supplies the resolved coverage database (RFC 0001): every page it
    /// records renders with that record's block states.
    pub fn with_coverage_database(mut self, database: Arc<CoverageDatabase>) -> Self {
        self.database = Some(database);
        self
    }

    /// Parses the pages the coverage engine should measure and returns
    /// their blocks (RFC 0001 §2): `locate` maps a page file to its
    /// repository-relative path and `coverage.scan` scope, or `None` to
    /// leave it unmeasured.
    pub fn measure_pages(
        &self,
        locate: impl Fn(&VirtualFile) -> Option<(String, usize)>,
    ) -> Result<Vec<MeasuredPage>, RenderError> {
        let mut measured = Vec::new();
        for file in self.published_pages() {
            let Some((repo_path, scope)) = locate(file) else {
                continue;
            };
            let page = self.parse_page(file)?;
            measured.push(MeasuredPage {
                coords: page.coords.clone(),
                url: page.url.clone(),
                repo_path,
                scope,
                blocks: self.spec_blocks(&page),
                section_ids: blockmap::section_ids(&page.document),
            });
        }
        Ok(measured)
    }

    /// The catalog the pipeline renders from.
    pub fn catalog(&self) -> &ContentCatalog {
        &self.catalog
    }

    /// The pages that become site pages: every page but the private ones.
    fn published_pages(&self) -> impl Iterator<Item = &VirtualFile> {
        self.catalog
            .files_of(Family::Page)
            .filter(|f| f.url.is_some())
    }

    /// Renders every page and builds every component's navigation tree.
    pub fn render_site(&self) -> Result<RenderedSite, RenderError> {
        // Phase 1: deferred parse of every page.
        let mut parsed: Vec<ParsedPage> = Vec::new();
        for file in self.published_pages() {
            parsed.push(self.parse_page(file)?);
        }

        // Phase 2a: snapshot the site-wide reference index.
        let mut index = SiteIndex::new();
        for page in &parsed {
            index.insert(
                page.coords.clone(),
                PageInfo::from_document(page.url.clone(), &page.document),
            );
        }

        // Phase 2a': aliases, which references resolve through.
        let start_page_warnings = aliases::register_start_pages(&self.catalog, &mut index)?;
        for page in &mut parsed {
            page.warnings.extend(aliases::register_page_aliases(
                &self.catalog,
                &mut index,
                &page.coords,
                &page.document,
            )?);
        }

        // Phase 2b': page diffs against the configured base, computed
        // while every parsed document is still immutable (PLAN.md §9.1).
        let mut diffs: Vec<Option<PageDiff>> = match &self.diff_base {
            None => vec![None; parsed.len()],
            Some(base) => parsed
                .iter()
                .map(|page| self.page_diff(page, &parsed, base))
                .collect(),
        };

        // Phase 2b + 3: resolve each page against the site and render it.
        let mut pages = Vec::new();
        for (page_index, page) in parsed.iter_mut().enumerate() {
            let own = index
                .get(&page.coords)
                .expect("every parsed page was indexed");
            let page_resolver = PageResolver::new(&self.catalog, &index, page.coords.clone(), own)
                .with_link_root(self.link_root(&page.url));
            let reference_warnings = page
                .document
                .resolve_references(&page_resolver, &HtmlInlineRenderer::new());
            for warning in reference_warnings {
                page.warnings
                    .push(format!("unresolved reference: {}", warning.target));
            }

            for target in page_resolver.into_unresolved() {
                page.warnings
                    .push(format!("unresolved reference: {target}"));
            }

            let contents = asciidoc_html5::convert_document(&page.document);
            let coverage = self.page_coverage(page);
            let overlay = blockmap::overlay_blocks(&page.document);
            let block_sources = self.block_sources(page, &overlay);
            let block_lines: Vec<u32> = overlay.iter().map(|b| b.start_line).collect();

            pages.push(RenderedPage {
                coords: page.coords.clone(),
                url: page.url.clone(),
                title_html: own.title_html.clone(),
                title_text: own.title_text.clone(),
                nav_text: own.nav_text.clone(),
                description: resolver::plain_attribute(&page.document, "description"),
                pagination: resolver::set_attribute(&page.document, "page-pagination"),
                toc_html: toc_html(&page.document),
                toc_title: resolver::plain_attribute(&page.document, "page-toctitle")
                    .filter(|title| !title.is_empty()),
                edit_url: page.edit_url.take(),
                contents,
                warnings: std::mem::take(&mut page.warnings),
                coverage,
                diff: diffs[page_index].take(),
                block_sources,
                block_lines,
            });
        }

        // Navigation trees, one per component version.
        let mut navs = Vec::new();
        let mut nav_warnings = Vec::new();
        for component in self.catalog.components() {
            let tree = self.build_nav(component, &index, &mut nav_warnings)?;
            navs.push((
                (component.desc.name.clone(), component.desc.version.clone()),
                tree,
            ));
        }

        let aliases = index.into_aliases();
        let mut positions: HashMap<Coords, usize> = pages
            .iter()
            .enumerate()
            .map(|(i, page)| (page.coords.clone(), i))
            .collect();
        for alias in &aliases {
            positions.insert(alias.coords.clone(), positions[&alias.target]);
        }

        Ok(RenderedSite {
            pages,
            navs,
            nav_warnings,
            aliases,
            start_page_warnings,
            positions,
        })
    }

    fn parse_page(&self, file: &VirtualFile) -> Result<ParsedPage, RenderError> {
        let component = self.component_of(&file.coords)?;
        let url = file
            .url
            .clone()
            .expect("only published pages are parsed, and they carry a URL");

        let source = std::fs::read_to_string(&file.src_path).map_err(|source| RenderError::Io {
            path: file.src_path.display().to_string(),
            source,
        })?;

        let options = self.build_options(file, component, Some(&url));
        let document = asciidoc_html5::load_deferred_with(&source, &options);

        // Debug and Info entries are diagnostics a host suppresses by default
        // (an absent `opts=optional` include, say), not problems.
        let mut warnings = document
            .warnings()
            .filter(|w| w.severity >= WarningSeverity::Warning)
            .map(|w| format!("{w:?}"))
            .collect::<Vec<_>>();
        self.check_images(&document, &file.coords, &mut warnings);

        Ok(ParsedPage {
            coords: file.coords.clone(),
            url,
            primary_file_name: primary_name_for(&file.src_path),
            src_path: absolute_source_path(&file.src_path),
            edit_url: file.edit_url.clone(),
            document,
            warnings,
        })
    }

    /// Warns, once per target, about each image that will not show: one the
    /// catalog does not hold, or one that can only be reached through the
    /// catalog (`module:pic.png`, `./pic.png`, `../pic.png`), because
    /// `asciidoc-html5` joins every target to `imagesdir`
    /// (<https://github.com/asciidoc-rs/asciidoc-html5/issues/496>).
    fn check_images(
        &self,
        document: &asciidoc_html5::Document,
        from: &Coords,
        warnings: &mut Vec<String>,
    ) {
        let mut seen = std::collections::HashSet::new();
        for image in document.catalog().images() {
            let target = image.target.as_str();
            if target.contains("://") || target.starts_with("data:") || !seen.insert(target) {
                continue;
            }
            let published = ResourceRef::parse(target)
                .and_then(|r| self.catalog.resolve(&r, from, Family::Image))
                .is_some_and(|file| file.url.is_some());
            if !published {
                warnings.push(format!("image not found: {target}"));
            } else if target.contains([':', '@', '$'])
                || target.starts_with("./")
                || climbs_above_start(target)
            {
                warnings.push(format!(
                    "image resource IDs are not supported yet: {target}"
                ));
            }
        }
    }

    /// Builds the load/convert options for one source file: safe mode,
    /// the catalog-backed include handler, attribute overrides
    /// (`Options::attribute` maps to the same API-only modification
    /// context the raw parser used), embedded output, and
    /// `data-source-line` annotations for exact overlay anchoring.
    ///
    /// `page_url` supplies the URL context for the `imagesdir` seed; nav
    /// files pass `None` (their links are resolved through the catalog,
    /// not attribute-relative paths).
    fn build_options(
        &self,
        file: &VirtualFile,
        component: &Component,
        page_url: Option<&str>,
    ) -> asciidoc_html5::Options {
        let include_handler = includes::CatalogIncludeHandler::new(
            self.catalog.clone(),
            file.coords.clone(),
            file.src_path.parent().map(|p| p.to_path_buf()),
        );

        let mut options = asciidoc_html5::Options::new()
            .safe_mode(SafeMode::Safe)
            .input_file(&file.src_path)
            .include_file_handler(include_handler)
            .standalone(false)
            .catalog_assets(true)
            .source_locations(true);

        // Site-wide attributes, then the component's (later wins).
        let component_attrs = component.attribute_seeds();
        for (name, value) in self.site_attrs.iter().chain(component_attrs.iter()) {
            if let Some(value) = value {
                options = options.attribute(name, value);
            }
        }

        // Page context attributes (Antora's page-* family). A versionless
        // component version has an empty version, and the component's title
        // is that of its latest version.
        let latest = self
            .catalog
            .latest_of(&component.desc.name)
            .unwrap_or(component);
        let version = component.desc.version.as_deref().unwrap_or_default();
        options = options
            .attribute("page-component-name", &component.desc.name)
            .attribute("page-component-version", version)
            .attribute("page-version", version)
            .attribute("page-component-title", latest.desc.title())
            .attribute(
                "page-component-display-version",
                component.display_version(),
            )
            .attribute(
                "page-component-latest-version",
                latest.desc.version.as_deref().unwrap_or_default(),
            )
            .attribute("page-module", &file.coords.module)
            .attribute("examplesdir", "example$")
            .attribute("partialsdir", "partial$");
        if latest.desc.version == component.desc.version {
            options = options.attribute("page-component-version-is-latest", "");
        }

        if let Some(origin) = &file.origin {
            options = options
                .attribute("page-origin-type", "git")
                .attribute("page-origin-url", &origin.url)
                .attribute("page-origin-start-path", &origin.start_path)
                .attribute("page-origin-refname", &origin.refname)
                .attribute("page-origin-reftype", origin.reftype.as_str())
                .attribute(
                    format!("page-origin-{}", origin.reftype.as_str()),
                    &origin.refname,
                )
                .attribute(
                    "page-origin-refhash",
                    origin.refhash.as_deref().unwrap_or("(worktree)"),
                );
            if let Some(worktree) = &origin.worktree {
                options = options.attribute("page-origin-worktree", worktree.display().to_string());
            }
        }
        if let Some(edit_url) = &file.edit_url {
            options = options.attribute("page-edit-url", edit_url);
        }

        // `imagesdir` and `attachmentsdir` point at the module's published
        // `_images/` and `_attachments/` directories, relative to the page,
        // so `image::name.png[]` and `link:{attachmentsdir}/name.zip[]`
        // resolve in place.
        if let Some(url) = page_url {
            options = options.attribute("page-relative-src-path", &file.coords.path);
            for (name, segment) in [("imagesdir", "_images"), ("attachmentsdir", "_attachments")] {
                if let Some(dir) = resource_dir_for(url, &file.coords, segment) {
                    let dir = format!("{}{dir}", self.link_root(url).unwrap_or_default());
                    options = options.attribute(name, dir);
                }
            }
        }

        options
    }

    fn build_nav(
        &self,
        component: &Component,
        index: &SiteIndex,
        warnings: &mut Vec<String>,
    ) -> Result<NavTree, RenderError> {
        let mut tree = NavTree::default();

        let nav_files: Vec<VirtualFile> = self
            .catalog
            .files_of(Family::Nav)
            .filter(|f| {
                f.coords.component == component.desc.name
                    && f.coords.version == component.desc.version
            })
            .cloned()
            .collect();

        for file in &nav_files {
            let source =
                std::fs::read_to_string(&file.src_path).map_err(|source| RenderError::Io {
                    path: file.src_path.display().to_string(),
                    source,
                })?;

            let options = self.build_options(file, component, None);
            let document = asciidoc_html5::load_deferred_with(&source, &options);

            // Nav entries resolve as if from a page at the nav's module
            // root.
            let nav_coords = Coords {
                component: file.coords.component.clone(),
                version: file.coords.version.clone(),
                module: file.coords.module.clone(),
                family: Family::Page,
                path: String::new(),
            };

            let mut context = navbuild::NavContext {
                catalog: &self.catalog,
                index,
                coords: &nav_coords,
                unresolved: Vec::new(),
            };
            navbuild::extend_tree(&mut tree, &document, &mut context);
            warnings.extend(
                context
                    .unresolved
                    .iter()
                    .map(|target| format!("{}: unresolved reference: {target}", file.coords)),
            );
        }

        Ok(tree)
    }

    /// The page's blocks as the coverage engine sees them: the overlay
    /// blocks with their page-file line spans.
    ///
    /// Block spans are preprocessed-source lines; a block spliced in by
    /// `include::` is translated out via the source map (its lines belong
    /// to another file) and carries no page lines. A block that merely
    /// *follows* an include keeps its translated top-level line.
    fn spec_blocks(&self, page: &ParsedPage) -> Vec<SpecBlock> {
        let source_map = page.document.source_map();
        blockmap::overlay_blocks(&page.document)
            .into_iter()
            .map(|block| {
                let page_lines = match source_map.original_file_and_line(block.start_line as usize)
                {
                    // Top-level content — the map reports the page's own
                    // file (its `primary_file_name`, or `None` when no
                    // name was set): use the translated line.
                    Some(origin)
                        if origin.file.is_none()
                            || origin.file.as_deref() == Some(&page.primary_file_name) =>
                    {
                        Some((origin.line as u32, block.line_count))
                    }
                    // Include-origin content (or unmapped): none of this
                    // page's lines apply.
                    _ => None,
                };
                SpecBlock {
                    context: block.unit.kind,
                    text: block.unit.text,
                    start_line: block.start_line,
                    line_count: block.line_count,
                    page_lines,
                    sections: block.sections,
                    kind: block.kind,
                }
            })
            .collect()
    }

    /// Computes a page's coverage: the resolved database record when the
    /// page is measured, else its pre-computed line data (found under the
    /// first matching scope) projected onto the page's blocks.
    fn page_coverage(&self, page: &ParsedPage) -> Option<PageCoverage> {
        if let Some(record) = self.database.as_ref().and_then(|db| db.page(&page.coords)) {
            return Some(record.coverage.clone());
        }

        let lines = self.coverage.iter().find_map(|scope| {
            if !scope.applies_to(&page.coords.component, page.coords.version.as_deref()) {
                return None;
            }
            scope.data.page_lines(&scope.prefix, &page.coords)
        })?;
        Some(PageCoverage::from_legacy_lines(
            lines,
            &self.spec_blocks(page),
        ))
    }

    /// Computes one page's diff against the configured base: the base
    /// document's overlay units vs this page's, classified block by
    /// block. `None` when the page has no base (oldest version, or no
    /// diffing possible).
    fn page_diff(
        &self,
        page: &ParsedPage,
        parsed: &[ParsedPage],
        base: &DiffBase,
    ) -> Option<PageDiff> {
        let new_units = blockmap::overlay_units(&page.document);

        let (base_units, base_label) = match base {
            DiffBase::PreviousVersion => {
                let versions = self.catalog.versions_of(&page.coords.component);
                let position = versions
                    .iter()
                    .position(|c| c.desc.version == page.coords.version)?;
                let previous = versions.get(position + 1)?;
                let label = previous.display_version();

                let base_coords = Coords {
                    version: previous.desc.version.clone(),
                    ..page.coords.clone()
                };
                let base_page = parsed.iter().find(|p| p.coords == base_coords);
                (
                    base_page.map(|p| blockmap::overlay_units(&p.document)),
                    label,
                )
            }
            DiffBase::Catalog { pipeline, label } => {
                // Match by resource coordinates; the version must agree
                // when the base catalog carries several versions.
                let candidates: Vec<&VirtualFile> = pipeline
                    .catalog
                    .files_of(Family::Page)
                    .filter(|f| {
                        f.url.is_some()
                            && f.coords.component == page.coords.component
                            && f.coords.module == page.coords.module
                            && f.coords.path == page.coords.path
                    })
                    .collect();
                let file = candidates
                    .iter()
                    .find(|f| f.coords.version == page.coords.version)
                    .or_else(|| (candidates.len() == 1).then(|| &candidates[0]))
                    .copied();

                let units = file.and_then(|file| {
                    // A base page that fails to parse simply yields no
                    // diff for this page.
                    let base_page = pipeline.parse_page(file).ok()?;
                    Some(blockmap::overlay_units(&base_page.document))
                });
                (units, label.clone())
            }
        };

        match base_units {
            None => {
                // The page is new relative to the base: every block is an
                // addition.
                let added = new_units.len();
                Some(PageDiff {
                    base_label,
                    new_page: true,
                    added,
                    removed: 0,
                    edited: 0,
                    blocks: vec![PageBlockChange::Added; added],
                })
            }
            Some(base_units) => {
                let diff = diff_blocks(&base_units, &new_units);
                let mut blocks = vec![PageBlockChange::Unchanged; new_units.len()];
                for change in &diff.changes {
                    match change {
                        BlockChange::Added { new } => blocks[*new] = PageBlockChange::Added,
                        BlockChange::Edited { new, diff_html, .. } => {
                            blocks[*new] = PageBlockChange::Edited {
                                diff_html: diff_html.clone(),
                            }
                        }
                        _ => {}
                    }
                }
                Some(PageDiff {
                    base_label,
                    new_page: false,
                    added: diff.added,
                    removed: diff.removed,
                    edited: diff.edited,
                    blocks,
                })
            }
        }
    }

    /// Traces every overlay block back to the source file and line it
    /// starts at (PLAN.md §9.3): the page's own file for top-level
    /// blocks, the resolved include target for spliced-in ones.
    fn block_sources(
        &self,
        page: &ParsedPage,
        overlay: &[blockmap::OverlayBlock],
    ) -> Vec<Option<(PathBuf, usize)>> {
        let source_map = page.document.source_map();
        let root_dir = page.src_path.parent();

        overlay
            .iter()
            .map(|block| {
                let origin = source_map.original_file_and_line(block.start_line as usize)?;
                match origin.file.as_deref() {
                    None => Some((page.src_path.clone(), origin.line)),
                    Some(name) if name == page.primary_file_name => {
                        Some((page.src_path.clone(), origin.line))
                    }
                    Some(target) => includes::resolve_include_source(
                        &self.catalog,
                        &page.coords,
                        root_dir,
                        target,
                    )
                    .map(|file| (file, origin.line)),
                }
            })
            .collect()
    }

    fn component_of(&self, coords: &Coords) -> Result<&Component, RenderError> {
        // Both coordinates matter: with several versions of one component
        // in the catalog, matching by name alone would hand every page the
        // first-scanned version's descriptor (attributes, title, nav).
        self.catalog
            .components()
            .iter()
            .find(|c| c.desc.name == coords.component && c.desc.version == coords.version)
            .ok_or_else(|| RenderError::UnknownComponent(coords.to_string()))
    }
}

/// The list of links to a page's sections: two levels of them, unless
/// `page-toclevels` gives another depth. Zero or less turns it off.
fn toc_html(document: &asciidoc_html5::Document) -> Option<String> {
    let levels = resolver::plain_attribute(document, "page-toclevels")
        .and_then(|levels| levels.trim().parse::<i32>().ok())
        .unwrap_or(2);
    let levels = usize::try_from(levels).ok().filter(|levels| *levels > 0)?;
    let options = asciidoc_html5::OutlineOptions::new().toclevels(levels);
    Some(asciidoc_html5::convert_outline_with(document, &options)).filter(|html| !html.is_empty())
}

/// Whether a relative path's `..` segments lead out of the directory it
/// starts in.
fn climbs_above_start(path: &str) -> bool {
    let mut depth = 0i32;
    path.split('/').any(|segment| {
        match segment {
            ".." => depth -= 1,
            "" | "." => {}
            _ => depth += 1,
        }
        depth < 0
    })
}

/// The `imagesdir` or `attachmentsdir` seed for a page: the relative path
/// from the page's URL to its module's published `segment` directory.
fn resource_dir_for(page_url: &str, coords: &Coords, segment: &str) -> Option<String> {
    let page_rel_html = coords
        .path
        .strip_suffix(".adoc")
        .map(|stem| format!("{stem}.html"))?;
    let module_base = page_url.strip_suffix(&page_rel_html)?;
    let probe = relative_url(page_url, &format!("{module_base}{segment}/_probe"));
    probe
        .strip_suffix("/_probe")
        .map(str::to_string)
        .or(Some(String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coords(module: &str, path: &str) -> Coords {
        Coords {
            component: "html5".to_string(),
            version: None,
            module: module.to_string(),
            family: Family::Page,
            path: path.to_string(),
        }
    }

    #[test]
    fn paths_climbing_above_their_start() {
        for path in ["../a.png", "a/../../b.png", "./../a.png"] {
            assert!(climbs_above_start(path), "{path}");
        }
        for path in ["a.png", "a/../b.png", "a/b/../../c.png", "./a.png"] {
            assert!(!climbs_above_start(path), "{path}");
        }
    }

    #[test]
    fn resource_dirs_relative_to_page_depth() {
        assert_eq!(
            resource_dir_for("html5/index.html", &coords("ROOT", "index.adoc"), "_images")
                .as_deref(),
            Some("_images")
        );
        assert_eq!(
            resource_dir_for(
                "html5/api/options.html",
                &coords("api", "options.adoc"),
                "_images"
            )
            .as_deref(),
            Some("_images")
        );
        assert_eq!(
            resource_dir_for(
                "html5/sub/deep.html",
                &coords("ROOT", "sub/deep.adoc"),
                "_images"
            )
            .as_deref(),
            Some("../_images")
        );
    }
}
