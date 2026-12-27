//! The Bokfell command line.
//!
//! `bokfell build` runs the pipeline: playbook → content catalog → render
//! → theme composition → static site. `bokfell serve` runs the same
//! pipeline into memory behind a watching dev server with live reload
//! (M2). `bokfell coverage scan|report|lint` drives the spec-coverage
//! engine (RFC 0001 §7) over the same playbook; `build` and `serve`
//! consume its database directly when the playbook configures a scan.

mod coverage;
mod sitemap;

use std::{
    net::SocketAddr,
    path::{Component as PathComponent, Path, PathBuf},
    sync::Arc,
};

use anyhow::{bail, Context};
use bokfell_aggregate::{worktree_origin, Aggregator, GitSource};
use bokfell_coverage::{CoverageData, CoverageDatabase, CoverageScope, PageCoverage, StateCounts};
use bokfell_model::{
    relative_url, Component, ContentCatalog, ContentRoot, Coords, Family, NavTree, Playbook,
    ResourceRef, SiteUrl,
};
use bokfell_render::{
    DiffBase, PageBlockChange, PageDiff, Pipeline, RenderedPage, RenderedSite, NOT_FOUND_URL,
};
use bokfell_theme::{
    coverage_level, escape_html, CoverageView, DiffView, PageContext, PageNav, Theme, VersionLink,
};
use clap::{Parser as ClapParser, Subcommand, ValueEnum};

use crate::coverage::LoadedRoot;

#[derive(ClapParser)]
#[command(
    name = "bokfell",
    version,
    about = "Documentation site generator for AsciiDoc"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Build the site described by a playbook.
    Build {
        /// Path to the playbook file.
        #[arg(short, long, default_value = "bokfell.yml")]
        playbook: PathBuf,

        /// Output directory (overrides the playbook's `output.dir`).
        #[arg(short, long)]
        out: Option<PathBuf>,

        /// Theme override directory (a `layout.html` there replaces the
        /// built-in layout).
        #[arg(long)]
        theme: Option<PathBuf>,

        /// Refresh cached remote repositories before building.
        #[arg(long)]
        fetch: bool,

        /// Diff every page against this git ref of its source (PR
        /// preview mode) instead of against the previous component
        /// version.
        #[arg(long, value_name = "REF")]
        diff_base: Option<String>,

        /// Exit with a failure when a message of this level or higher was
        /// reported. The site is still written.
        #[arg(long, value_enum, value_name = "LEVEL", default_value_t = FailureLevel::Error)]
        log_failure_level: FailureLevel,
    },

    /// Build into memory and serve with file watching and live reload.
    Serve {
        /// Path to the playbook file.
        #[arg(short, long, default_value = "bokfell.yml")]
        playbook: PathBuf,

        /// Theme override directory.
        #[arg(long)]
        theme: Option<PathBuf>,

        /// Port to serve on (binds 127.0.0.1).
        #[arg(long, default_value_t = 8000)]
        port: u16,

        /// Refresh cached remote repositories before the initial build.
        #[arg(long)]
        fetch: bool,

        /// Diff every page against this git ref of its source (PR
        /// preview mode) instead of against the previous component
        /// version.
        #[arg(long, value_name = "REF")]
        diff_base: Option<String>,

        /// Editor command for click-to-source editing; `{file}` and
        /// `{line}` are substituted (e.g. "code --goto {file}:{line}").
        /// Defaults to $BOKFELL_EDITOR, then `code` when available.
        #[arg(long, value_name = "TEMPLATE")]
        editor: Option<String>,
    },

    /// Spec coverage: scan claims and coverage maps, report, lint.
    Coverage {
        #[command(subcommand)]
        action: CoverageCommand,
    },
}

#[derive(Subcommand)]
enum CoverageCommand {
    /// Aggregate, parse the measured pages, scan the test roots and
    /// coverage maps, resolve, and write the coverage database.
    Scan {
        /// Path to the playbook file.
        #[arg(short, long, default_value = "bokfell.yml")]
        playbook: PathBuf,

        /// Refresh cached remote repositories first.
        #[arg(long)]
        fetch: bool,

        /// Where to write the database (overrides `coverage.database`).
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Print the coverage rollups from the database (scanning first when
    /// there is none yet).
    Report {
        /// Path to the playbook file.
        #[arg(short, long, default_value = "bokfell.yml")]
        playbook: PathBuf,

        /// The output format.
        #[arg(long, value_enum, default_value_t = ReportFormat::Table)]
        format: ReportFormat,

        /// The database to read (overrides `coverage.database`).
        #[arg(long)]
        database: Option<PathBuf>,
    },

    /// Print review findings: unresolved targets, unclassified blocks,
    /// stale planned entries, heuristic disagreements.
    Lint {
        /// Path to the playbook file.
        #[arg(short, long, default_value = "bokfell.yml")]
        playbook: PathBuf,

        /// The database to read (overrides `coverage.database`).
        #[arg(long)]
        database: Option<PathBuf>,
    },
}

/// The least severe message that makes `build` fail.
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum FailureLevel {
    /// Fail on warnings (such as a broken xref) as well as errors.
    Warn,
    /// Fail on errors only.
    Error,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ReportFormat {
    /// A plain-text table per page and component.
    Table,
    /// The coverage database as JSON.
    Json,
    /// Codecov-style per-line JSON (block states projected onto lines).
    Codecov,
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Build {
            playbook,
            out,
            theme,
            fetch,
            diff_base,
            log_failure_level,
        } => build(
            &playbook,
            out.as_deref(),
            theme.as_deref(),
            fetch,
            diff_base.as_deref(),
            log_failure_level,
        ),
        Command::Serve {
            playbook,
            theme,
            port,
            fetch,
            diff_base,
            editor,
        } => serve(
            &playbook,
            theme.as_deref(),
            port,
            fetch,
            diff_base.as_deref(),
            editor.as_deref(),
        ),
        Command::Coverage { action } => match action {
            CoverageCommand::Scan {
                playbook,
                fetch,
                out,
            } => coverage_scan(&playbook, fetch, out.as_deref()),
            CoverageCommand::Report {
                playbook,
                format,
                database,
            } => coverage_report(&playbook, format, database.as_deref()),
            CoverageCommand::Lint { playbook, database } => {
                coverage_lint(&playbook, database.as_deref())
            }
        },
    }
}

/// One composed site output: `(site-root-relative URL, bytes)`.
type SiteFiles = Vec<(String, Vec<u8>)>;

/// The site-root-relative URL of the coverage dashboard page.
const COVERAGE_DASHBOARD_URL: &str = "coverage.html";

/// The site-root-relative URL of the what-changed index page.
const CHANGES_INDEX_URL: &str = "whats-changed.html";

/// The site-root-relative URL of the site root's own page.
const ROOT_INDEX_URL: &str = "index.html";

/// The playbook's content, aggregated and cataloged.
struct LoadedSite {
    playbook: Playbook,
    aggregator: Aggregator,
    catalog: ContentCatalog,
    /// Every content root, with what the coverage scan needs to place its
    /// pages in a repository.
    roots: Vec<LoadedRoot>,
    /// Pre-computed per-line coverage (the interim input), per source.
    coverage_scopes: Vec<CoverageScope>,
}

/// Runs playbook → aggregate → catalog.
fn load_site(playbook_path: &Path, fetch: bool) -> anyhow::Result<LoadedSite> {
    let playbook = Playbook::load(playbook_path)?;

    let cache_dir = playbook
        .runtime
        .cache_dir
        .as_deref()
        .map(|dir| playbook.resolve_path(dir))
        .unwrap_or_else(Aggregator::default_cache_dir);
    let aggregator = Aggregator::new(cache_dir, fetch || playbook.runtime.fetch);

    let mut catalog = ContentCatalog::new();
    let mut roots: Vec<LoadedRoot> = Vec::new();
    let mut coverage_scopes: Vec<CoverageScope> = Vec::new();
    for source in &playbook.content.sources {
        source.validate().map_err(anyhow::Error::msg)?;

        // The component versions this source contributes, so its coverage
        // (if any) applies to exactly those pages and no others.
        let mut contributed: Vec<(String, Option<String>)> = Vec::new();

        let edit_url = source
            .edit_url
            .clone()
            .unwrap_or_else(|| playbook.content.edit_url.clone());
        if let Some(path) = &source.path {
            let root = playbook.resolve_path(path);
            let key = catalog
                .scan_root(ContentRoot {
                    path: root.clone(),
                    origin: worktree_origin(&root).map(Arc::new),
                    edit_url,
                    ..Default::default()
                })
                .with_context(|| format!("scanning content source {}", root.display()))?;
            contributed.push(key.clone());
            roots.push(LoadedRoot {
                component: key,
                root,
                git: None,
            });
        } else {
            // A git source: aggregate each matched ref into a content
            // root.
            let url =
                coverage::resolve_repo_url(&playbook, source.url.as_deref().expect("validated"));
            let git_source = GitSource {
                url: url.clone(),
                branches: source.branches.clone(),
                tags: source.tags.clone(),
                start_path: source.start_path.clone(),
                start_paths: source.start_paths.clone().unwrap_or_default(),
                version_from_ref: source.version_from_ref,
            };
            let collected = aggregator.collect(&git_source)?;
            for root in collected {
                let start_path = root.origin.start_path.clone();
                let key = catalog
                    .scan_root(ContentRoot {
                        path: root.path.clone(),
                        version_override: root.version_override,
                        origin: Some(Arc::new(root.origin)),
                        edit_url: edit_url.clone(),
                    })
                    .with_context(|| {
                        format!(
                            "scanning {} ref {} ({})",
                            url,
                            root.refname,
                            root.path.display()
                        )
                    })?;
                contributed.push(key.clone());
                roots.push(LoadedRoot {
                    component: key,
                    root: root.path,
                    git: Some((url.clone(), start_path)),
                });
            }
        }

        // Pre-computed spec coverage (PLAN.md §9.2), scoped to this
        // source's component versions.
        if !source.coverage.is_empty() {
            let mut data = CoverageData::new();
            for file in &source.coverage {
                data.load(&playbook.resolve_path(file))?;
            }
            let data = Arc::new(data);
            if source.start_paths.is_some() && source.coverage_prefix.is_none() {
                // Each root has a prefix of its own.
                let first = roots.len() - contributed.len();
                for root in &roots[first..] {
                    let (_, start_path) = root.git.as_ref().expect("start paths are git-only");
                    coverage_scopes.push(CoverageScope {
                        data: Arc::clone(&data),
                        prefix: start_path.clone(),
                        components: vec![root.component.clone()],
                    });
                }
            } else {
                coverage_scopes.push(CoverageScope {
                    data,
                    prefix: source.effective_coverage_prefix(),
                    components: contributed,
                });
            }
        }
    }
    if catalog.components().is_empty() {
        bail!("no components found in the playbook's content sources");
    }

    Ok(LoadedSite {
        playbook,
        aggregator,
        catalog,
        roots,
        coverage_scopes,
    })
}

/// How to compose the site.
#[derive(Clone, Debug, Default)]
struct ComposeOptions {
    theme_dir: Option<PathBuf>,
    fetch: bool,
    diff_base_ref: Option<String>,
    /// Serve mode: emit edit targets and collect the editable allowlist.
    edit: bool,
    /// Whether coverage resolution errors abort the build (`build`)
    /// rather than print as warnings (`serve`).
    coverage_errors_fatal: bool,
}

/// A composed site.
#[derive(Debug)]
struct ComposedSite {
    files: SiteFiles,
    /// The source files the pages trace back to (the edit API's allowlist;
    /// empty unless `edit` was requested).
    editable: std::collections::HashSet<PathBuf>,
    /// How many warnings were reported along the way.
    warning_count: usize,
}

/// Prints warnings to stderr as they surface, and counts them.
#[derive(Debug, Default)]
struct WarningLog {
    count: usize,
}

impl WarningLog {
    fn warn(&mut self, message: impl std::fmt::Display) {
        eprintln!("warning: {message}");
        self.count += 1;
    }
}

/// Runs playbook → catalog → render → theme and returns every site file.
///
/// Warnings are printed to stderr as they surface.
fn compose_site(playbook_path: &Path, options: &ComposeOptions) -> anyhow::Result<ComposedSite> {
    let mut log = WarningLog::default();
    let site = load_site(playbook_path, options.fetch)?;
    let playbook = &site.playbook;

    // Page diffing (PLAN.md §9.1): PR-preview mode against a named ref,
    // or (by default) each page against its previous component version.
    let diff_base = match options.diff_base_ref.as_deref() {
        Some(reference) => {
            let base = base_catalog(playbook, &site.aggregator, reference, &mut log)?;
            if base.components().is_empty() {
                bail!("--diff-base {reference}: no content source could be aggregated at that ref");
            }
            DiffBase::Catalog {
                pipeline: Box::new(Pipeline::new(base, playbook.attribute_seeds())),
                label: reference.to_string(),
            }
        }
        None => DiffBase::PreviousVersion,
    };

    // The path the site is served under: `serve` always serves it from the
    // root of its own host.
    let root_path = match &playbook.site.url {
        Some(site) if !options.edit => site.root_path(),
        _ => "/".to_string(),
    };

    let mut pipeline = Pipeline::new(site.catalog, playbook.attribute_seeds())
        .with_coverage(site.coverage_scopes)
        .with_diff(diff_base)
        .with_root_path(root_path.clone());

    // Spec coverage (RFC 0001): scan the configured repositories and hand
    // the resolved database straight to the pipeline.
    let mut database: Option<Arc<CoverageDatabase>> = None;
    if !playbook.coverage.scan.is_empty() {
        let db = coverage::scan(playbook, &site.aggregator, &pipeline, &site.roots)?;
        if !db.errors.is_empty() {
            for error in &db.errors {
                eprintln!("error[coverage/{}]: {error}", error.kind.token());
            }
            if options.coverage_errors_fatal {
                bail!(
                    "{} spec-coverage error(s); fix the claims or coverage maps above (or \
                     run `bokfell coverage lint`)",
                    db.errors.len()
                );
            }
        }
        let db = Arc::new(db);
        pipeline = pipeline.with_coverage_database(db.clone());
        database = Some(db);
    }

    let rendered = pipeline.render_site()?;
    let theme = Theme::load(options.theme_dir.as_deref())?;

    let navs: std::collections::HashMap<(&str, Option<&str>), &NavTree> = rendered
        .navs
        .iter()
        .map(|((name, version), tree)| ((name.as_str(), version.as_deref()), tree))
        .collect();
    let empty_nav = NavTree::default();
    let start_url = start_page_url(playbook, pipeline.catalog(), &rendered)?;
    let link_template = playbook.coverage.link_template.as_deref();

    let site_url = playbook.site.url.as_ref();
    let absolute_url = |url: &str| site_url.and_then(|site| site.absolute(url));

    // Composes a page that has no source of its own.
    let site_title = playbook.site.title.as_str();
    let generated_page = |url: &str, title: &str, contents: &str, root_path: Option<&str>| {
        theme.compose_page(&PageContext {
            site_title,
            url,
            title_html: Some(title),
            title_text: Some(title),
            contents,
            nav: &empty_nav,
            page_nav: PageNav::default(),
            home_url: ROOT_INDEX_URL,
            description: None,
            edit_url: None,
            site_url: site_url.map(SiteUrl::as_str),
            canonical_url: None,
            root_path,
            versions: &[],
            coverage: None,
            diff: None,
            overlay_json: None,
        })
    };

    let mut files: SiteFiles = Vec::new();

    for warning in rendered
        .start_page_warnings
        .iter()
        .chain(&rendered.nav_warnings)
    {
        log.warn(warning);
    }
    for page in &rendered.pages {
        for warning in &page.warnings {
            log.warn(format_args!("{}: {warning}", page.coords));
        }

        let nav = navs
            .get(&(
                page.coords.component.as_str(),
                page.coords.version.as_deref(),
            ))
            .copied()
            .unwrap_or(&empty_nav);

        let component = pipeline.catalog().components().iter().find(|c| {
            c.desc.name == page.coords.component && c.desc.version == page.coords.version
        });

        // This page in another version of its component, which may have it
        // under a new name and keep the old one as an alias.
        let page_in = |component: &Component| {
            rendered
                .page(&Coords {
                    version: component.desc.version.clone(),
                    ..page.coords.clone()
                })
                .filter(|p| {
                    p.coords.component == component.desc.name
                        && p.coords.version == component.desc.version
                })
        };

        // The page-version selector: this page across the component's
        // versions, highest first.
        let versions: Vec<VersionLink> = pipeline
            .catalog()
            .versions_of(&page.coords.component)
            .into_iter()
            .map(|component| VersionLink {
                label: component.display_version(),
                url: page_in(component).map(|p| p.url.clone()),
                current: component.desc.version == page.coords.version,
            })
            .collect();

        // Search engines should index the newest version of the page that is
        // not a prerelease (Antora's rule). An authored 404 page is served at
        // any URL, and has none to index.
        let not_found = page.url == NOT_FOUND_URL;
        let canonical_url = pipeline
            .catalog()
            .versions_of(&page.coords.component)
            .into_iter()
            .filter(|component| !not_found && !component.is_prerelease())
            .find_map(page_in)
            .and_then(|p| absolute_url(&p.url));

        let html = theme.compose_page(&PageContext {
            site_title,
            url: &page.url,
            title_html: page.title_html.as_deref(),
            title_text: page.title_text.as_deref(),
            contents: &page.contents,
            nav,
            page_nav: PageNav {
                component_title: component.map(|c| c.desc.title()),
                component_url: component
                    .and_then(|c| pipeline.catalog().start_page_of(c))
                    .and_then(|file| file.url.as_deref()),
                nav_text: page.nav_text.as_deref(),
                pagination: page.pagination.as_deref(),
                toc_html: page.toc_html.as_deref(),
                toc_title: page.toc_title.as_deref(),
            },
            home_url: ROOT_INDEX_URL,
            description: page.description.as_deref(),
            edit_url: page.edit_url.as_deref(),
            site_url: site_url.map(SiteUrl::as_str),
            canonical_url: canonical_url.as_deref(),
            root_path: not_found.then_some(root_path.as_str()),
            versions: &versions,
            coverage: page.coverage.as_ref().map(coverage_view),
            diff: diff_view(page),
            overlay_json: overlay_json(page, database.as_deref(), link_template, options.edit),
        })?;
        files.push((page.url.clone(), html.into_bytes()));
    }

    // The what-changed index, when any page changed against its base.
    let changed: Vec<&RenderedPage> = rendered
        .pages
        .iter()
        .filter(|p| p.diff.as_ref().is_some_and(PageDiff::is_changed))
        .collect();
    if !changed.is_empty() {
        if rendered.pages.iter().any(|p| p.url == CHANGES_INDEX_URL) {
            log.warn(format_args!(
                "skipping the generated what-changed index: an authored page \
                 already publishes at {CHANGES_INDEX_URL}"
            ));
        } else {
            let contents = changes_index(&changed);
            let html = generated_page(CHANGES_INDEX_URL, "What Changed", &contents, None)?;
            files.push((CHANGES_INDEX_URL.to_string(), html.into_bytes()));
        }
    }

    // The site-wide coverage dashboard, when any page carries coverage.
    let covered: Vec<&RenderedPage> = rendered
        .pages
        .iter()
        .filter(|p| p.coverage.is_some())
        .collect();
    if rendered
        .pages
        .iter()
        .any(|p| p.url == COVERAGE_DASHBOARD_URL)
    {
        // An authored page owns the dashboard URL (a versionless ROOT
        // component can publish `coverage.adoc` there); never overwrite
        // authored content with generated output.
        log.warn(format_args!(
            "skipping the generated coverage dashboard: an authored page \
             already publishes at {COVERAGE_DASHBOARD_URL}"
        ));
    } else if !covered.is_empty() {
        let contents = coverage_dashboard(&covered, pipeline.catalog());
        let html = generated_page(COVERAGE_DASHBOARD_URL, "Spec Coverage", &contents, None)?;
        files.push((COVERAGE_DASHBOARD_URL.to_string(), html.into_bytes()));
    }

    // The page for missing URLs, unless the site brings its own.
    let publishes = |url: &str| rendered.pages.iter().any(|p| p.url == url);
    if !publishes(NOT_FOUND_URL) {
        let contents = not_found_contents(&format!("{root_path}{start_url}"));
        let html = generated_page(NOT_FOUND_URL, "Page Not Found", &contents, Some(&root_path))?;
        files.push((NOT_FOUND_URL.to_string(), html.into_bytes()));
    }

    if let Some(site_url) = site_url {
        files.extend(sitemap::files(
            site_url,
            pipeline.catalog(),
            &rendered.pages,
        ));
    }

    // Published static resources (images, attachments).
    for family in [Family::Image, Family::Attachment] {
        for file in pipeline.catalog().files_of(family) {
            if let Some(url) = &file.url {
                let bytes = std::fs::read(&file.src_path)
                    .with_context(|| format!("reading {}", file.src_path.display()))?;
                files.push((url.clone(), bytes));
            }
        }
    }

    // The static search index (PLAN.md §12): a lead entry per page plus
    // one per anchored section, so results land on the section itself.
    let entries: Vec<bokfell_search::SearchEntry> = rendered
        .pages
        .iter()
        .flat_map(|page| {
            bokfell_search::page_entries(
                page.title_text.as_deref().unwrap_or(&page.url),
                &page.url,
                &page.contents,
            )
        })
        .collect();
    files.push((
        "_/search-index.json".to_string(),
        bokfell_search::index_json(&entries).into_bytes(),
    ));

    // Theme assets, and the redirect from the site root unless a page of
    // the ROOT component publishes there.
    files.extend(theme.assets());
    let redirect = |from: &str, to: &str| {
        let html = Theme::redirect_page(&relative_url(from, to), absolute_url(to).as_deref());
        (from.to_string(), html.into_bytes())
    };
    if !publishes(ROOT_INDEX_URL) {
        files.push(redirect(ROOT_INDEX_URL, &start_url));
    }

    // Page aliases. The site root is taken care of above.
    for alias in &rendered.aliases {
        let target = rendered.page(&alias.target).expect("aliases lead to pages");
        if alias.url == ROOT_INDEX_URL {
            continue;
        }
        if files.iter().any(|(url, _)| *url == alias.url) {
            log.warn(format_args!(
                "skipping the redirect for the page alias {}: another file \
                 publishes at {}",
                alias.coords, alias.url
            ));
            continue;
        }
        files.push(redirect(&alias.url, &target.url));
    }

    // The edit API's allowlist: every source file a rendered block
    // traces back to, plus every locally sourced test file a claim
    // points at (RFC 0001 §8's locality rule).
    let mut editable = std::collections::HashSet::new();
    if options.edit {
        for page in &rendered.pages {
            for source in page.block_sources.iter().flatten() {
                editable.insert(source.0.clone());
            }
        }
        if let Some(db) = &database {
            for claim in &db.claims {
                if let Some(path) = &claim.site.local_path {
                    editable.insert(path.clone());
                }
            }
        }
    }

    Ok(ComposedSite {
        files,
        editable,
        warning_count: log.count,
    })
}

fn build(
    playbook_path: &Path,
    out: Option<&Path>,
    theme_dir: Option<&Path>,
    fetch: bool,
    diff_base: Option<&str>,
    failure_level: FailureLevel,
) -> anyhow::Result<()> {
    let playbook = Playbook::load(playbook_path)?;
    let out_dir = out
        .map(Path::to_path_buf)
        .unwrap_or_else(|| playbook.output_dir());

    let site = compose_site(
        playbook_path,
        &ComposeOptions {
            theme_dir: theme_dir.map(Path::to_path_buf),
            fetch,
            diff_base_ref: diff_base.map(str::to_string),
            edit: false,
            coverage_errors_fatal: true,
        },
    )?;
    let count = site.files.len();
    for (url, bytes) in site.files {
        write_output(&out_dir, &url, &bytes)?;
    }

    println!(
        "Site generation complete: {count} files → {}",
        out_dir.display()
    );

    // Checked last, so that every warning is reported and the site is
    // there to inspect, as with Antora's option of the same name.
    if failure_level == FailureLevel::Warn && site.warning_count > 0 {
        bail!(
            "{} warning(s) reported, and --log-failure-level is warn",
            site.warning_count
        );
    }
    Ok(())
}

fn serve(
    playbook_path: &Path,
    theme_dir: Option<&Path>,
    port: u16,
    fetch: bool,
    diff_base: Option<&str>,
    editor: Option<&str>,
) -> anyhow::Result<()> {
    // Watch the playbook, every *local directory* content source, the
    // local test roots and spec maps of the coverage scan, and the theme
    // directory (git sources are cache-backed and not watched).
    let playbook = Playbook::load(playbook_path)?;
    let mut watch: Vec<PathBuf> = vec![playbook_path.to_path_buf()];
    for source in &playbook.content.sources {
        if let Some(path) = &source.path {
            watch.push(playbook.resolve_path(path));
        }
        for file in &source.coverage {
            watch.push(playbook.resolve_path(file));
        }
    }
    for scan in &playbook.coverage.scan {
        if let Some(path) = &scan.path {
            let dir = playbook.resolve_path(path);
            for tests in &scan.tests {
                watch.push(dir.join(tests));
            }
            if let Some(spec_map) = &scan.spec_map {
                watch.push(dir.join(spec_map));
            }
        }
    }
    if let Some(dir) = theme_dir {
        watch.push(dir.to_path_buf());
    }

    let playbook_path = playbook_path.to_path_buf();
    let mut options = ComposeOptions {
        theme_dir: theme_dir.map(Path::to_path_buf),
        fetch,
        diff_base_ref: diff_base.map(str::to_string),
        edit: true,
        coverage_errors_fatal: false,
    };
    let builder: bokfell_serve::SiteBuilder = Box::new(move || {
        let options_now = options.clone();
        options.fetch = false;
        compose_site(&playbook_path, &options_now)
            .map(|site| bokfell_serve::SiteBuild {
                files: site.files.into_iter().collect(),
                editable: site.editable,
            })
            .map_err(|e| format!("{e:#}"))
    });

    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    bokfell_serve::serve(
        builder,
        bokfell_serve::ServeOptions {
            addr,
            watch,
            editor: editor_command(editor),
            ..Default::default()
        },
    )?;
    Ok(())
}

/// `bokfell coverage scan`: writes the database and lists every
/// resolution error with provenance; exits non-zero when there are any.
fn coverage_scan(playbook_path: &Path, fetch: bool, out: Option<&Path>) -> anyhow::Result<()> {
    let (db, path) = run_scan(playbook_path, fetch, out)?;
    let (components, total) = db.rollups();
    println!(
        "Scanned {} page(s) in {} component version(s), {} claim(s): {}% verified \
         ({} verified, {} planned, {} uncovered, {} unclassified; {} out of scope, {} \
         non-normative)",
        db.pages.len(),
        components.len(),
        db.claims.len(),
        total.percent_verified(),
        total.verified,
        total.planned,
        total.uncovered,
        total.unclassified,
        total.out_of_scope,
        total.non_normative,
    );
    println!("Coverage database written to {}", path.display());
    if !db.errors.is_empty() {
        for error in &db.errors {
            eprintln!("error[coverage/{}]: {error}", error.kind.token());
        }
        bail!("{} spec-coverage error(s)", db.errors.len());
    }
    Ok(())
}

/// Runs the scan and writes the database, returning both.
fn run_scan(
    playbook_path: &Path,
    fetch: bool,
    out: Option<&Path>,
) -> anyhow::Result<(CoverageDatabase, PathBuf)> {
    let site = load_site(playbook_path, fetch)?;
    if site.playbook.coverage.scan.is_empty() {
        bail!(
            "{}: no `coverage.scan` entries — nothing to scan",
            playbook_path.display()
        );
    }
    let pipeline = Pipeline::new(site.catalog, site.playbook.attribute_seeds());
    let db = coverage::scan(&site.playbook, &site.aggregator, &pipeline, &site.roots)?;

    let path = out
        .map(Path::to_path_buf)
        .unwrap_or_else(|| site.playbook.coverage_database());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(&path, db.to_json()).with_context(|| format!("writing {}", path.display()))?;
    Ok((db, path))
}

/// Reads the database at `--database` (or the playbook's location),
/// scanning first when there is none yet.
fn load_database(
    playbook_path: &Path,
    database: Option<&Path>,
) -> anyhow::Result<CoverageDatabase> {
    let playbook = Playbook::load(playbook_path)?;
    let path = database
        .map(Path::to_path_buf)
        .unwrap_or_else(|| playbook.coverage_database());
    if path.is_file() {
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        return CoverageDatabase::from_json(&text)
            .map_err(|e| anyhow::anyhow!("{}: not a coverage database: {e}", path.display()));
    }
    eprintln!(
        "note: no coverage database at {}; scanning first",
        path.display()
    );
    run_scan(playbook_path, false, Some(&path)).map(|(db, _)| db)
}

fn coverage_report(
    playbook_path: &Path,
    format: ReportFormat,
    database: Option<&Path>,
) -> anyhow::Result<()> {
    let db = load_database(playbook_path, database)?;
    let out = match format {
        ReportFormat::Table => bokfell_coverage::report::table(&db),
        ReportFormat::Json => db.to_json(),
        ReportFormat::Codecov => bokfell_coverage::report::codecov_json(&db),
    };
    print!("{out}");
    if !out.ends_with('\n') {
        println!();
    }
    Ok(())
}

fn coverage_lint(playbook_path: &Path, database: Option<&Path>) -> anyhow::Result<()> {
    let db = load_database(playbook_path, database)?;
    let out = bokfell_coverage::report::lint(&db);
    if out.is_empty() {
        println!("No findings: every target resolves and every block is classified.");
    } else {
        print!("{out}");
    }
    if !db.errors.is_empty() {
        bail!("{} spec-coverage error(s)", db.errors.len());
    }
    Ok(())
}

/// Resolves the editor for click-to-source editing: the `--editor` flag,
/// then `$BOKFELL_EDITOR`, then `code --goto` when VS Code's CLI is on
/// the PATH. `None` leaves the edit endpoint answering with guidance.
fn editor_command(flag: Option<&str>) -> Option<bokfell_serve::EditorCommand> {
    if let Some(template) = flag {
        return bokfell_serve::EditorCommand::parse(template);
    }
    if let Ok(template) = std::env::var("BOKFELL_EDITOR") {
        return bokfell_serve::EditorCommand::parse(&template);
    }

    // `code --goto file:line` is the one broadly-installed GUI editor
    // CLI; terminal editors need a TTY the server doesn't have.
    let code_available = std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            let candidate = dir.join("code");
            candidate.is_file() || (cfg!(windows) && dir.join("code.cmd").is_file())
        })
    });
    if code_available {
        return bokfell_serve::EditorCommand::parse("code --goto {file}:{line}");
    }
    None
}

/// Resolves the playbook's `site.start_page` (or falls back to the first
/// page) to a site-root-relative URL.
fn start_page_url(
    playbook: &Playbook,
    catalog: &ContentCatalog,
    site: &RenderedSite,
) -> anyhow::Result<String> {
    if let Some(spec) = &playbook.site.start_page {
        let reference = ResourceRef::parse(spec)
            .with_context(|| format!("invalid site.start_page {spec:?}"))?;

        // A start page spec should be fully qualified; default missing
        // coordinates from the first component.
        let first = &catalog.components()[0].desc;
        let from = Coords {
            component: first.name.clone(),
            version: first.version.clone(),
            module: "ROOT".to_string(),
            family: Family::Page,
            path: String::new(),
        };

        let page = site
            .page(&catalog.resolve_coords(&reference, &from, Family::Page))
            .with_context(|| format!("site.start_page {spec:?} does not match any page"))?;
        return Ok(page.url.clone());
    }

    // The ROOT component's start page, when it has one, is the site's.
    let root_alias = site.aliases.iter().find(|a| a.url == ROOT_INDEX_URL);
    root_alias
        .and_then(|alias| site.page(&alias.target))
        .or_else(|| site.pages.iter().find(|p| p.url == ROOT_INDEX_URL))
        .or_else(|| site.pages.first())
        .map(|p| p.url.clone())
        .context("site has no pages")
}

/// Builds the body of the page for missing URLs.
fn not_found_contents(start_href: &str) -> String {
    format!(
        "<div class=\"paragraph\">\n<p>There is no page at this address. It may have \
         been moved or removed. Try the search above, or go to the \
         <a href=\"{}\">start page</a>.</p>\n</div>\n",
        escape_html(start_href)
    )
}

/// Builds one page's coverage presentation (the rollup numbers for the
/// badge).
fn coverage_view(coverage: &PageCoverage) -> CoverageView {
    CoverageView {
        percent: coverage.percent_verified(),
        verified: coverage.counts.verified,
        planned: coverage.counts.planned,
        uncovered: coverage.counts.uncovered,
        unclassified: coverage.counts.unclassified,
        out_of_scope: coverage.counts.out_of_scope,
        non_normative: coverage.counts.non_normative,
        dashboard_url: COVERAGE_DASHBOARD_URL.to_string(),
    }
}

/// Builds one page's diff presentation, when the page changed against
/// its base.
fn diff_view(page: &RenderedPage) -> Option<DiffView> {
    let diff = page.diff.as_ref().filter(|d| d.is_changed())?;
    Some(DiffView {
        base_label: diff.base_label.clone(),
        new_page: diff.new_page,
        added: diff.added,
        removed: diff.removed,
        edited: diff.edited,
        changes_url: CHANGES_INDEX_URL.to_string(),
    })
}

/// Builds the combined client overlay payload: the block-pairing
/// selector plus per-block arrays for the overlays this page carries —
/// coverage entries (`{s: state, r: reason, t: [tracking, url], c:
/// [claims]}`, each claim `{l: label, f: "file:line", n: line, t:
/// test index, u: url, e: [file, line]}` with `e` only in serve mode for
/// local test files) and a `tests` table holding each distinct
/// enclosing test function once (`{f: file, l: first line, n: name, h:
/// [highlighted line html], u: url, e: [file, line]}`), diff changes
/// (`null` unchanged, `"added"`, or `["edited", word_diff_html]`), and
/// (in serve mode) edit targets (`[file, line]` per block). `<` is
/// escaped so the JSON embeds safely in a `<script>` element.
fn overlay_json(
    page: &RenderedPage,
    database: Option<&CoverageDatabase>,
    link_template: Option<&str>,
    edit: bool,
) -> Option<String> {
    // The test functions this page's claims sit in, highlighted once
    // each. Two repositories can hold the same relative file, so the
    // identity is the claim's scan scope plus file plus start line.
    let mut tests: Vec<serde_json::Value> = Vec::new();
    let mut test_index: std::collections::HashMap<(usize, String, u32), usize> =
        std::collections::HashMap::new();
    let mut test_entry = |claim: &bokfell_coverage::Claim| -> Option<usize> {
        let (fn_line, source) = (claim.site.fn_line?, claim.site.fn_source.as_deref()?);
        let key = (claim.site.scope, claim.site.file.clone(), fn_line);
        if let Some(&index) = test_index.get(&key) {
            return Some(index);
        }
        let mut t = serde_json::Map::new();
        t.insert("f".into(), serde_json::json!(claim.site.file));
        t.insert("l".into(), serde_json::json!(fn_line));
        t.insert("n".into(), serde_json::json!(claim.site.test_fn));
        t.insert(
            "h".into(),
            serde_json::json!(bokfell_theme::highlight_rust_lines(source)),
        );
        if let Some(url) = coverage::claim_url_at(claim, fn_line, link_template) {
            t.insert("u".into(), serde_json::json!(url));
        }
        if let (true, Some(path)) = (edit, &claim.site.local_path) {
            t.insert(
                "e".into(),
                serde_json::json!([path.display().to_string(), fn_line]),
            );
        }
        let index = tests.len();
        tests.push(serde_json::Value::Object(t));
        test_index.insert(key, index);
        Some(index)
    };

    let coverage = page.coverage.as_ref().map(|cov| {
        serde_json::json!(cov
            .blocks
            .iter()
            .map(|block| {
                let mut entry = serde_json::Map::new();
                entry.insert("s".into(), serde_json::json!(block.state.token()));
                if let Some(reason) = &block.reason {
                    entry.insert("r".into(), serde_json::json!(reason));
                }
                if let Some(tracking) = &block.tracking {
                    entry.insert("t".into(), serde_json::json!([tracking.raw, tracking.url]));
                }
                if let Some(db) = database {
                    let claims: Vec<serde_json::Value> = block
                        .claims
                        .iter()
                        .filter_map(|&index| db.claims.get(index))
                        .map(|claim| {
                            let mut c = serde_json::Map::new();
                            c.insert("l".into(), serde_json::json!(claim.label()));
                            c.insert(
                                "f".into(),
                                serde_json::json!(format!(
                                    "{}:{}",
                                    claim.site.file, claim.site.line
                                )),
                            );
                            c.insert("n".into(), serde_json::json!(claim.site.line));
                            if let Some(index) = test_entry(claim) {
                                c.insert("t".into(), serde_json::json!(index));
                            }
                            if let Some(url) = coverage::claim_url(claim, link_template) {
                                c.insert("u".into(), serde_json::json!(url));
                            }
                            if let (true, Some(path)) = (edit, &claim.site.local_path) {
                                c.insert(
                                    "e".into(),
                                    serde_json::json!([
                                        path.display().to_string(),
                                        claim.site.line
                                    ]),
                                );
                            }
                            serde_json::Value::Object(c)
                        })
                        .collect();
                    if !claims.is_empty() {
                        entry.insert("c".into(), serde_json::Value::Array(claims));
                    }
                }
                serde_json::Value::Object(entry)
            })
            .collect::<Vec<_>>())
    });
    let diff = page.diff.as_ref().filter(|d| d.is_changed()).map(|d| {
        serde_json::json!(d
            .blocks
            .iter()
            .map(|change| match change {
                PageBlockChange::Unchanged => serde_json::Value::Null,
                PageBlockChange::Added => serde_json::json!("added"),
                PageBlockChange::Edited { diff_html } => serde_json::json!(["edited", diff_html]),
            })
            .collect::<Vec<_>>())
    });
    let edit_targets = edit
        .then(|| {
            page.block_sources
                .iter()
                .map(|source| match source {
                    Some((file, line)) => {
                        serde_json::json!([file.display().to_string(), line])
                    }
                    None => serde_json::Value::Null,
                })
                .collect::<Vec<_>>()
        })
        .filter(|targets| targets.iter().any(|t| !t.is_null()))
        .map(serde_json::Value::Array);

    if coverage.is_none() && diff.is_none() && edit_targets.is_none() {
        return None;
    }

    let mut payload = serde_json::Map::new();
    payload.insert(
        "selector".to_string(),
        serde_json::json!(bokfell_render::overlay_client_selector()),
    );
    // Exact anchors: each overlay block's preprocessed start line, the
    // value its rendered container carries as `data-source-line`
    // (asciidoc-html5 0.2.2, issue #339). The selector walk above stays
    // as the fallback for content without the annotations.
    payload.insert("lines".to_string(), serde_json::json!(page.block_lines));
    if let Some(coverage) = coverage {
        payload.insert("coverage".to_string(), coverage);
    }
    if !tests.is_empty() {
        payload.insert("tests".to_string(), serde_json::Value::Array(tests));
    }
    if let Some(diff) = diff {
        payload.insert("diff".to_string(), diff);
    }
    if let Some(edit_targets) = edit_targets {
        payload.insert("edit".to_string(), edit_targets);
    }
    Some(
        serde_json::Value::Object(payload)
            .to_string()
            .replace('<', "\\u003c"),
    )
}

/// Builds the what-changed index page body: every changed page with its
/// base and change counts.
fn changes_index(changed: &[&RenderedPage]) -> String {
    let mut out = String::from(
        "<div class=\"changes-index\">\n\
         <p>Pages that differ from their comparison base (the previous \
         component version, or the base ref in PR-preview mode).</p>\n\
         <table>\n<thead><tr><th>Page</th><th>Compared to</th>\
         <th>Added</th><th>Edited</th><th>Removed</th></tr></thead>\n<tbody>\n",
    );
    for page in changed {
        let diff = page.diff.as_ref().expect("filtered to changed pages");
        let label = page.title_text.as_deref().unwrap_or(&page.url);
        let counts = if diff.new_page {
            "<td colspan=\"3\"><span class=\"new-page\">new page</span></td>".to_string()
        } else {
            format!(
                "<td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>",
                diff.added, diff.edited, diff.removed
            )
        };
        out.push_str(&format!(
            "<tr><td><a href=\"{href}\">{label}</a> \
             <span class=\"page-url\">{url}</span></td>\
             <td>{base}</td>{counts}</tr>\n",
            href = escape_html(&relative_url(CHANGES_INDEX_URL, &page.url)),
            label = escape_html(label),
            url = escape_html(&page.url),
            base = escape_html(&diff.base_label),
        ));
    }
    out.push_str("</tbody>\n</table>\n</div>\n");
    out
}

/// Builds the base catalog for PR-preview mode: every content source
/// re-aggregated at `base_ref`. Git sources aggregate that ref directly;
/// a directory source is looked up in its enclosing git repository (and
/// skipped with a warning when it has none).
fn base_catalog(
    playbook: &Playbook,
    aggregator: &bokfell_aggregate::Aggregator,
    base_ref: &str,
    log: &mut WarningLog,
) -> anyhow::Result<ContentCatalog> {
    let mut catalog = ContentCatalog::new();
    for source in &playbook.content.sources {
        let git_source = if let Some(path) = &source.path {
            let root = playbook.resolve_path(path);
            let Some((repo_root, start_path)) = enclosing_repo(&root) else {
                log.warn(format_args!(
                    "--diff-base: skipping content source {} \
                     (not inside a git repository)",
                    root.display()
                ));
                continue;
            };
            GitSource {
                url: repo_root.display().to_string(),
                branches: Vec::new(),
                tags: Vec::new(),
                start_path,
                start_paths: Vec::new(),
                version_from_ref: false,
            }
        } else {
            let url =
                coverage::resolve_repo_url(playbook, source.url.as_deref().expect("validated"));
            GitSource {
                url,
                branches: Vec::new(),
                tags: Vec::new(),
                start_path: source.start_path.clone(),
                start_paths: source.start_paths.clone().unwrap_or_default(),
                version_from_ref: false,
            }
        };

        // `collect_ref` tries the ref as a branch, then as a tag — never
        // both, so a same-named branch and tag can't scan twice.
        for root in aggregator.collect_ref(&git_source, base_ref)? {
            catalog
                .scan_source_versioned(&root.path, root.version_override.as_deref())
                .with_context(|| {
                    format!("scanning diff base {base_ref} ({})", root.path.display())
                })?;
        }
    }
    Ok(catalog)
}

/// Finds the git repository containing `path`: the repository root and
/// `path` relative to it (as a start path).
fn enclosing_repo(path: &Path) -> Option<(PathBuf, String)> {
    let canonical = path.canonicalize().ok()?;
    let mut dir = canonical.as_path();
    loop {
        if dir.join(".git").exists() {
            let start_path = canonical
                .strip_prefix(dir)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            return Some((dir.to_path_buf(), start_path));
        }
        dir = dir.parent()?;
    }
}

/// Builds the dashboard page body (RFC 0001 §8): per-page and
/// per-component stacked bars over the five states, out-of-scope beside
/// the bar, unclassified called out as the review queue.
fn coverage_dashboard(covered: &[&RenderedPage], catalog: &ContentCatalog) -> String {
    let mut out = String::from(
        "<div class=\"coverage-dashboard\">\n\
         <p>Each block of a measured page is <span class=\"cov-verified\">verified</span> \
         (a test claims it), <span class=\"cov-planned\">planned</span> (a tracked gap), \
         <span class=\"cov-uncovered\">uncovered</span> (normative, unclaimed), or \
         <span class=\"cov-unclassified\">unclassified</span> (nobody has decided yet — \
         the review queue). Out-of-scope and non-normative blocks leave the denominator; \
         out-of-scope counts stay visible beside every bar.</p>\n\
         <p class=\"cov-legend\"><span class=\"verified\">verified</span>\
         <span class=\"planned\">planned</span><span class=\"uncovered\">uncovered</span>\
         <span class=\"unclassified\">unclassified</span></p>\n\
         <table>\n<thead><tr><th>Page</th><th>Coverage</th><th>Verified</th>\
         <th>Planned</th><th>Uncovered</th><th>Unclassified</th><th>Out of scope</th>\
         <th>Non-normative</th></tr></thead>\n<tbody>\n",
    );

    // Group by component version in catalog order; pages least-verified
    // first within a component.
    let mut total = StateCounts::default();
    for component in catalog.components() {
        let mut pages: Vec<&&RenderedPage> = covered
            .iter()
            .filter(|p| {
                p.coords.component == component.desc.name
                    && p.coords.version == component.desc.version
            })
            .collect();
        if pages.is_empty() {
            continue;
        }
        pages.sort_by(|a, b| {
            let (ca, cb) = (a.coverage.as_ref().unwrap(), b.coverage.as_ref().unwrap());
            ca.percent_verified()
                .cmp(&cb.percent_verified())
                .then_with(|| a.url.cmp(&b.url))
        });

        let mut subtotal = StateCounts::default();
        for page in &pages {
            subtotal.add_counts(&page.coverage.as_ref().unwrap().counts);
        }
        total.add_counts(&subtotal);
        let label = format!(
            "{}{}",
            component.desc.title(),
            component
                .desc
                .display_version
                .clone()
                .or_else(|| component.desc.version.clone())
                .map(|v| format!(" {v}"))
                .unwrap_or_default()
        );
        out.push_str(&format!(
            "<tr class=\"component\"><td>{label}</td>{cells}</tr>\n",
            label = escape_html(&label),
            cells = dashboard_cells(&subtotal),
        ));
        for page in pages {
            let counts = &page.coverage.as_ref().unwrap().counts;
            let label = page.title_text.as_deref().unwrap_or(&page.url);
            out.push_str(&format!(
                "<tr><td><a href=\"{href}\">{label}</a> \
                 <span class=\"page-url\">{url}</span></td>{cells}</tr>\n",
                href = escape_html(&relative_url(COVERAGE_DASHBOARD_URL, &page.url)),
                label = escape_html(label),
                url = escape_html(&page.url),
                cells = dashboard_cells(counts),
            ));
        }
    }

    out.push_str(&format!(
        "</tbody>\n<tfoot><tr><td>All measured pages</td>{cells}</tr></tfoot>\n\
         </table>\n</div>\n",
        cells = dashboard_cells(&total),
    ));
    out
}

/// The dashboard cells of one row: the stacked bar with the percentage,
/// then the five counts plus non-normative.
fn dashboard_cells(counts: &StateCounts) -> String {
    let denominator = counts.denominator();
    let width = |n: usize| -> String {
        (n * 100)
            .checked_div(denominator)
            .map_or_else(|| "0".to_string(), |w| w.to_string())
    };
    let percent = counts.percent_verified();
    let unclassified = if counts.unclassified > 0 {
        format!(
            "<span class=\"review-queue\">{}</span>",
            counts.unclassified
        )
    } else {
        "0".to_string()
    };
    format!(
        "<td class=\"state\"><span class=\"cov-{level}\">{percent}%</span> \
         <span class=\"cov-bar\" title=\"{v} verified, {p} planned, {u} uncovered, {n} unclassified of {d}\">\
         <span class=\"verified\" style=\"width:{wv}%\"></span>\
         <span class=\"planned\" style=\"width:{wp}%\"></span>\
         <span class=\"uncovered\" style=\"width:{wu}%\"></span>\
         <span class=\"unclassified\" style=\"width:{wn}%\"></span></span></td>\
         <td class=\"num\">{v}</td><td class=\"num\">{p}</td><td class=\"num\">{u}</td>\
         <td class=\"num\">{unclassified}</td><td class=\"num\">{o}</td><td class=\"num\">{nn}</td>",
        level = coverage_level(percent),
        v = counts.verified,
        p = counts.planned,
        u = counts.uncovered,
        n = counts.unclassified,
        d = denominator,
        o = counts.out_of_scope,
        nn = counts.non_normative,
        wv = width(counts.verified),
        wp = width(counts.planned),
        wu = width(counts.uncovered),
        wn = width(counts.unclassified),
    )
}

/// Writes the file at `url`, which must stay inside `out_dir`: URLs hold
/// names that the content sources choose.
fn write_output(out_dir: &Path, url: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let is_inside = Path::new(url)
        .components()
        .all(|part| matches!(part, PathComponent::Normal(_)));
    if !is_inside {
        bail!("refusing to write outside the output directory: {url}");
    }
    let path = out_dir.join(url);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    /// Serve mode composes with edit targets: the overlay carries the
    /// local file of every claim and inlined test function, the edit
    /// API's allowlist admits those files, and resolution errors warn
    /// instead of failing the build.
    #[test]
    fn edit_mode_exposes_local_test_files() {
        let base = std::env::temp_dir().join(format!("bokfell-edit-mode-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        write(
            &base.join("docs/antora.yml"),
            "name: live\nversion: ~\nnav:\n- modules/ROOT/nav.adoc\n",
        );
        write(
            &base.join("docs/modules/ROOT/nav.adoc"),
            "* xref:index.adoc[]\n",
        );
        write(
            &base.join("docs/modules/ROOT/pages/index.adoc"),
            "= Live\n\nA rule under test.\n\nA rule that drifted.\n",
        );
        write(
            &base.join("tests/live.rs"),
            "macro_rules! verifies { ($($t:tt)*) => {}; }\n\n\
             #[test]\nfn holds() {\n    \
             verifies!(\"docs/modules/ROOT/pages/index.adoc\", \"A rule under test.\");\n}\n\n\
             #[test]\nfn stale() {\n    \
             verifies!(\"docs/modules/ROOT/pages/index.adoc\", \"the old wording\");\n}\n",
        );
        let playbook = base.join("bokfell.yml");
        write(
            &playbook,
            "site:\n  title: Live\n\
             content:\n  sources:\n    - path: docs\n\
             coverage:\n  scan:\n    - path: .\n      tests: [tests]\n",
        );

        let ComposedSite {
            files, editable, ..
        } = compose_site(
            &playbook,
            &ComposeOptions {
                edit: true,
                coverage_errors_fatal: false,
                ..Default::default()
            },
        )
        .unwrap();
        let test_file = base.join("tests/live.rs").canonicalize().unwrap();
        assert!(
            editable
                .iter()
                .any(|p| p.canonicalize().ok() == Some(test_file.clone())),
            "{editable:?}"
        );
        assert!(editable
            .iter()
            .any(|p| p.ends_with("docs/modules/ROOT/pages/index.adoc")));

        let (_, page) = files
            .iter()
            .find(|(url, _)| url == "live/index.html")
            .expect("index page");
        let page = String::from_utf8_lossy(page);
        assert!(page.contains("\"s\":\"verified\""), "{page}");
        assert_eq!(page.matches("\"e\":[").count(), 2, "{page}");

        // The same fixture fails a build, where errors are fatal.
        let err = compose_site(
            &playbook,
            &ComposeOptions {
                coverage_errors_fatal: true,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("1 spec-coverage error(s)"),
            "{err}"
        );

        std::fs::remove_dir_all(&base).ok();
    }

    /// Special characters and typographic replacements in a title come out
    /// once-escaped everywhere the plain title is used.
    #[test]
    fn escapes_titles_once() {
        let base = std::env::temp_dir().join(format!("bokfell-titles-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        for (dir, body) in [("v1", "Old."), ("v2", "New.")] {
            let root = base.join(dir);
            let version = &dir[1..];
            write(
                &root.join("antora.yml"),
                &format!("name: demo\nversion: '{version}'\nnav:\n- modules/ROOT/nav.adoc\n"),
            );
            write(
                &root.join("modules/ROOT/nav.adoc"),
                "* xref:roadmap.adoc[Label & <x> a--it's]\n* xref:roadmap.adoc[]\n",
            );
            write(
                &root.join("modules/ROOT/pages/roadmap.adoc"),
                &format!("= Roadmap & <Status> now--it's\n\n{body}\n"),
            );
        }
        let playbook = base.join("bokfell.yml");
        write(
            &playbook,
            "site:\n  title: T\ncontent:\n  sources:\n    - path: v1\n    - path: v2\n",
        );

        let ComposedSite { files, .. } =
            compose_site(&playbook, &ComposeOptions::default()).unwrap();
        let file = |url: &str| {
            let (_, bytes) = files.iter().find(|(u, _)| u == url).unwrap();

            // The em dash is followed by a zero-width space.
            String::from_utf8_lossy(bytes).replace('\u{200b}', "")
        };

        let escaped = "Roadmap &amp; &lt;Status&gt; now—it’s";
        let page = file("demo/2/roadmap.html");
        assert!(
            page.contains(&format!("<title>{escaped} :: T</title>")),
            "{page}"
        );
        assert!(page.contains(&format!(">{escaped}</a>")), "{page}");
        assert!(page.contains(">Label &amp; &lt;x&gt; a—it’s</a>"), "{page}");

        let changes = file(CHANGES_INDEX_URL);
        assert!(changes.contains(&format!(">{escaped}</a>")), "{changes}");

        let index: serde_json::Value = serde_json::from_str(&file("_/search-index.json")).unwrap();
        assert_eq!(index[0]["title"], "Roadmap & <Status> now—it’s");

        std::fs::remove_dir_all(&base).ok();
    }

    /// Composes a site and returns its text files by URL.
    fn compose(
        playbook: &Path,
        options: &ComposeOptions,
    ) -> std::collections::BTreeMap<String, String> {
        let ComposedSite { files, .. } = compose_site(playbook, options).unwrap();
        files
            .into_iter()
            .map(|(url, bytes)| (url, String::from_utf8_lossy(&bytes).into_owned()))
            .collect()
    }

    #[test]
    fn site_url_drives_canonical_links_sitemaps_and_the_404_page() {
        let base = std::env::temp_dir().join(format!("bokfell-site-url-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        for (dir, descriptor, pages) in [
            ("a", "name: one\nversion: '1.0'\n", &["x", "old"][..]),
            ("b", "name: one\nversion: '2.0'\n", &["x", "sp ace"]),
            (
                "c",
                "name: one\nversion: '3.0'\nprerelease: true\n",
                &["x", "old", "new"],
            ),
            ("d", "name: two\nversion: ~\n", &["index"]),
        ] {
            write(&base.join(dir).join("antora.yml"), descriptor);
            for page in pages {
                write(
                    &base
                        .join(dir)
                        .join(format!("modules/ROOT/pages/{page}.adoc")),
                    "= Page\n\nAt {site-url}.\n",
                );
            }
        }
        let playbook = base.join("bokfell.yml");
        let write_playbook = |url: &str, sources: &str| {
            write(
                &playbook,
                &format!(
                    "site:\n  title: T\n  start_page: one::x.adoc\n{url}\
                     content:\n  sources: {sources}\n"
                ),
            );
        };
        let all = "[{path: a}, {path: b}, {path: c}, {path: d}]";
        let canonical = |html: &str| {
            let rest = html.split_once("<link rel=\"canonical\" href=\"")?.1;
            Some(rest.split_once('"').unwrap().0.to_string())
        };
        let options = ComposeOptions::default();

        write_playbook("  url: https://ex.org/docs/\n", all);
        let site = compose(&playbook, &options);
        for (page, expected) in [
            ("one/1.0/x.html", Some("one/2.0/x.html")),
            ("one/3.0/x.html", Some("one/2.0/x.html")),
            ("one/2.0/sp ace.html", Some("one/2.0/sp%20ace.html")),
            ("one/1.0/old.html", Some("one/1.0/old.html")),
            ("one/3.0/old.html", Some("one/1.0/old.html")),
            ("one/3.0/new.html", None),
            ("two/index.html", Some("two/index.html")),
            ("index.html", Some("one/2.0/x.html")),
            ("404.html", None),
        ] {
            assert_eq!(
                canonical(&site[page]),
                expected.map(|url| format!("https://ex.org/docs/{url}")),
                "{page}"
            );
        }
        assert!(site["two/index.html"].contains("At <a href=\"https://ex.org/docs/\""));

        let locations = |file: &str| -> Vec<String> {
            site[file]
                .split("<loc>https://ex.org/docs/")
                .skip(1)
                .map(|rest| rest.split_once("</loc>").unwrap().0.to_string())
                .collect()
        };
        assert_eq!(
            locations("sitemap.xml"),
            ["sitemap-one.xml", "sitemap-two.xml"]
        );
        assert_eq!(
            locations("sitemap-one.xml"),
            [
                "one/3.0/new.html",
                "one/3.0/old.html",
                "one/3.0/x.html",
                "one/2.0/sp%20ace.html",
                "one/2.0/x.html",
                "one/1.0/old.html",
                "one/1.0/x.html",
            ]
        );
        assert_eq!(locations("sitemap-two.xml"), ["two/index.html"]);

        // The 404 page is served at any depth, so nothing in it is relative.
        let not_found = &site["404.html"];
        assert!(not_found.contains("<a href=\"/docs/one/2.0/x.html\">start page</a>"));
        for attribute in ["href=\"", "src=\""] {
            for link in not_found.split(attribute).skip(1) {
                assert!(
                    link.starts_with("/docs/") || link.starts_with("https://"),
                    "{link}"
                );
            }
        }

        // `serve` has the site at the root of its own host.
        let served = compose(
            &playbook,
            &ComposeOptions {
                edit: true,
                ..Default::default()
            },
        );
        assert!(served["404.html"].contains("href=\"/_/bokfell.css\""));

        // One component: one sitemap file.
        write_playbook("  url: https://ex.org\n", "[{path: b}]");
        let site = compose(&playbook, &options);
        assert!(site["sitemap.xml"].contains("<loc>https://ex.org/one/2.0/x.html</loc>"));
        assert_eq!(site.keys().filter(|url| url.ends_with(".xml")).count(), 1);

        // A path alone locates the 404 page's links, but nothing absolute.
        for (url, css) in [("  url: /docs\n", "/docs/_/"), ("", "/_/")] {
            write_playbook(url, all);
            let site = compose(&playbook, &options);
            assert!(site["404.html"].contains(&format!("href=\"{css}bokfell.css\"")));
            assert!(site.values().all(|text| canonical(text).is_none()));
            assert!(!site.keys().any(|url| url.ends_with(".xml")));
        }

        std::fs::remove_dir_all(&base).ok();
    }

    /// Pages of the ROOT component can publish where generated ones go.
    #[test]
    fn authored_root_pages_win_over_generated_ones() {
        let base = std::env::temp_dir().join(format!("bokfell-root-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        write(&base.join("docs/antora.yml"), "name: ROOT\nversion: ~\n");
        for page in ["index", "404"] {
            write(
                &base.join(format!("docs/modules/ROOT/pages/{page}.adoc")),
                &format!("= My {page}\n\nxref:index.adoc[]\n\nimage::a.png[]\n"),
            );
        }
        write(&base.join("docs/modules/ROOT/images/a.png"), "png");
        let playbook = base.join("bokfell.yml");
        write(
            &playbook,
            "site: {title: T, url: 'https://ex.org/sub'}\ncontent: {sources: [{path: docs}]}\n",
        );

        let ComposedSite { files, .. } =
            compose_site(&playbook, &ComposeOptions::default()).unwrap();
        for (url, title) in [("index.html", "My index"), ("404.html", "My 404")] {
            let found: Vec<_> = files.iter().filter(|(u, _)| u == url).collect();
            assert_eq!(found.len(), 1, "{url}");
            assert!(String::from_utf8_lossy(&found[0].1).contains(title));
        }
        let site = compose(&playbook, &ComposeOptions::default());
        assert!(site["404.html"].contains("href=\"/sub/_/bokfell.css\""));
        assert!(!site["404.html"].contains("canonical"));
        assert!(site["404.html"].contains("<a href=\"/sub/index.html\">My index</a>"));
        assert!(site["404.html"].contains("src=\"/sub/_images/a.png\""));
        assert!(site["index.html"].contains("src=\"_images/a.png\""));
        assert!(!site["sitemap.xml"].contains("404"));

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn pages_link_to_their_source_and_carry_its_description() {
        let base = std::env::temp_dir().join(format!("bokfell-edit-url-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let repo = base.join("repo");
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["-c", "user.name=F", "-c", "user.email=f@example.invalid"])
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        let write_docs = |name: &str| {
            write(
                &repo.join("docs/antora.yml"),
                &format!("name: {name}\nversion: ~\n"),
            );
        };
        write_docs("demo");
        write(
            &repo.join("docs/modules/ROOT/pages/sub/a b.adoc"),
            "= Page\n:description: The \"best\" & <only> page\n\n\
             ({page-origin-type}|{page-origin-url}|{page-origin-start-path}|\
             {page-origin-refname}|{page-origin-reftype}|{page-origin-refhash}|\
             {page-edit-url})\n\n\
             ifdef::page-origin-tag[tag]\n\nifdef::page-origin-worktree[worktree]\n",
        );
        write(
            &repo.join("docs/modules/ROOT/pages/plain.adoc"),
            "= Plain\n:description:\n",
        );
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "one"]);
        git(&["tag", "v1"]);
        git(&["remote", "add", "origin", "git@github.com:acme/widgets.git"]);

        let playbook = base.join("bokfell.yml");
        let page = |content: &str, name: &str| {
            write(
                &playbook,
                &format!(
                    "site: {{title: T}}\nruntime: {{cache_dir: cache}}\ncontent: {{{content}}}\n"
                ),
            );
            let mut site = compose(&playbook, &ComposeOptions::default());
            site.remove(&format!("demo/{name}.html")).unwrap()
        };
        let edit_link = |html: &str| {
            let (before, _) = html.split_once("\">Edit this page</a>")?;
            Some(before.rsplit_once("<a href=\"").unwrap().1.to_string())
        };
        let blob = "docs/modules/ROOT/pages/sub/a%20b.adoc";

        // A directory inside a repository.
        let html = page("sources: [{path: repo/docs}]", "sub/a b");
        assert!(html.contains(
            "<meta name=\"description\" content=\"The &quot;best&quot; &amp; &lt;only&gt; page\">"
        ));
        let link = format!("https://github.com/acme/widgets/edit/main/{blob}");
        assert_eq!(edit_link(&html).as_deref(), Some(link.as_str()));
        for expected in [
            "(git|",
            "https://github.com/acme/widgets.git|docs|main|branch|(worktree)|",
            ">worktree<",
        ] {
            assert!(html.contains(expected), "{expected}: {html}");
        }

        let html = page("sources: [{path: repo/docs}]", "plain");
        assert!(!html.contains("name=\"description\""));

        // A tag is not editable, so its link shows the file.
        let tag = "url: repo, tags: [v1], start_path: docs";
        let html = page(&format!("sources: [{{{tag}}}]"), "sub/a b");
        let link = format!("https://github.com/acme/widgets/blob/v1/{blob}");
        assert_eq!(edit_link(&html).as_deref(), Some(link.as_str()));
        assert!(html.contains("|docs|v1|tag|"), "{html}");
        assert!(html.contains(">tag<") && !html.contains(">worktree<"));

        // The source's setting wins over the one for all sources.
        let pattern = "https://ex.org/{refname}/{path}";
        let html = page(
            &format!("edit_url: false, sources: [{{{tag}, edit_url: '{pattern}'}}]"),
            "sub/a b",
        );
        let link = format!("https://ex.org/v1/{blob}");
        assert_eq!(edit_link(&html).as_deref(), Some(link.as_str()));
        let html = page(&format!("edit_url: false, sources: [{{{tag}}}]"), "sub/a b");
        assert_eq!(edit_link(&html), None);

        // A detached HEAD, as in many CI checkouts.
        git(&["checkout", "-q", "--detach"]);
        let html = page("sources: [{path: repo/docs}]", "plain");
        assert_eq!(
            edit_link(&html).as_deref(),
            Some("https://github.com/acme/widgets/edit/HEAD/docs/modules/ROOT/pages/plain.adoc")
        );

        // An unknown host.
        git(&["remote", "set-url", "origin", "https://git.example.org/a/b"]);
        let html = page("sources: [{path: repo/docs}]", "plain");
        assert_eq!(edit_link(&html), None);

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn pages_get_navigation_aids() {
        let base = std::env::temp_dir().join(format!("bokfell-page-nav-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let page = |path: &str, text: &str| write(&base.join("modules/ROOT").join(path), text);
        write(
            &base.join("bokfell.yml"),
            "site: {title: T}\ncontent: {sources: [{path: .}]}\n\
             asciidoc: {attributes: {page-pagination: ''}}\n",
        );
        write(
            &base.join("antora.yml"),
            "name: demo\ntitle: Demo\nversion: ~\nstart_page: start.adoc\n\
             nav: [modules/ROOT/nav.adoc]\n",
        );
        page(
            "nav.adoc",
            ".xref:guide.adoc[Guides]\n* xref:a.adoc[]\n* link:a.html[Not a page]\n\
             * xref:attachment$data.zip[Data]\n\n\
             .Rest\n* xref:b.adoc[The & B]\n",
        );
        page("attachments/data.zip", "zip");
        page("pages/index.adoc", "= Index\n");
        page("pages/start.adoc", "= Start\n");
        page("pages/guide.adoc", "= Guide\n:page-toclevels: 0\n\n== S\n");
        page(
            "pages/a.adoc",
            "= A\n:navtitle: Short A\n:sectnums:\n\n[#one]\n== One `x` xref:b.adoc[]\n\n\
             === Two\n\n==== Three\n",
        );
        page(
            "pages/b.adoc",
            "= B\n:page-toclevels: 1\n:page-toctitle: On this page\n\n== One\n\n=== Two\n",
        );

        let site = compose(&base.join("bokfell.yml"), &ComposeOptions::default());
        let contains = |url: &str, parts: &[&str]| {
            for part in parts {
                assert!(site[url].contains(part), "{part}: {}", site[url]);
            }
        };
        contains(
            "demo/a.html",
            &[
                // The title of a list is the parent of its items.
                "<li><a href=\"start.html\">Demo</a></li>",
                "<li><a href=\"guide.html\">Guides</a></li>",
                "<li><a href=\"a.html\" aria-current=\"page\">Short A</a></li>",
                "rel=\"prev\" href=\"guide.html\">Guides</a>",
                "rel=\"next\" href=\"b.html\">The &amp; B</a>",
                ">Contents</p>",
                "<a href=\"#one\">1. One <code>x</code> B</a>",
                "<a href=\"#_two\">1.1. Two</a>",
            ],
        );
        assert!(!site["demo/a.html"].contains("href=\"#_three\""));
        contains(
            "demo/b.html",
            &[
                "<li>Rest</li>",
                ">On this page</p>",
                "<a href=\"#_one\">One</a>",
            ],
        );
        assert!(!site["demo/b.html"].contains("href=\"#_two\""));
        assert!(!site["demo/b.html"].contains("rel=\"next\""));
        contains(
            "demo/start.html",
            &["rel=\"next\" href=\"guide.html\">Guides</a>"],
        );
        assert!(!site["demo/guide.html"].contains("page-toc"));

        // Not in the navigation: breadcrumbs alone.
        contains(
            "demo/index.html",
            &["<li><a href=\"index.html\" aria-current=\"page\">Index</a></li>"],
        );
        for part in ["class=\"pagination\"", "page-toc"] {
            assert!(!site["demo/index.html"].contains(part));
            assert!(!site["404.html"].contains(part));
        }
        assert!(!site["404.html"].contains("breadcrumbs"));

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn aliases_and_start_pages_redirect_and_resolve() {
        let base = std::env::temp_dir().join(format!("bokfell-aliases-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let page = |dir: &str, path: &str, text: &str| {
            write(&base.join(dir).join("modules").join(path), text);
        };
        let playbook = base.join("bokfell.yml");
        let write_playbook = |start_page: &str| {
            write(
                &playbook,
                &format!(
                    "site: {{title: T, url: 'https://ex.org'{start_page}}}\n\
                     content: {{sources: [{{path: a}}, {{path: b}}, {{path: r}}]}}\n"
                ),
            );
        };

        // Version 2.0 renamed a page, and starts at one that isn't its index.
        write(&base.join("a/antora.yml"), "name: demo\nversion: '1.0'\n");
        page("a", "ROOT/pages/index.adoc", "= Home\n");
        page("a", "ROOT/pages/old.adoc", "= Old\n");
        write(
            &base.join("b/antora.yml"),
            "name: demo\nversion: '2.0'\nstart_page: guide:start.adoc\n\
             nav: [modules/ROOT/nav.adoc]\n",
        );
        page(
            "b",
            "ROOT/nav.adoc",
            "* xref:old.adoc[]\n* xref:index.adoc[]\n",
        );
        page("b", "guide/pages/start.adoc", "= Start\n");
        page(
            "b",
            "ROOT/pages/sub/new.adoc",
            "= New\n:page-aliases: old.adoc, , ./near, 1.0@back.adoc, gone::x.adoc,\\\n\
             image$x.png, dir/, _hidden.adoc\n\n\
             xref:old.adoc[] xref:near.adoc[] xref:index.adoc[] xref:sub/near.adoc#f[Near]\n",
        );
        write(
            &base.join("r/antora.yml"),
            "name: ROOT\nversion: ~\nstart_page: hello.adoc\n",
        );
        page(
            "r",
            "ROOT/pages/hello.adoc",
            "= Hello\n\nxref:demo::index.adoc[]\n",
        );

        write_playbook("");
        let site = compose(&playbook, &ComposeOptions::default());
        for (alias, href, target) in [
            ("demo/2.0/old.html", "sub/new.html", "demo/2.0/sub/new.html"),
            (
                "demo/2.0/sub/near.html",
                "new.html",
                "demo/2.0/sub/new.html",
            ),
            (
                "demo/1.0/back.html",
                "../2.0/sub/new.html",
                "demo/2.0/sub/new.html",
            ),
            (
                "gone/x.html",
                "../demo/2.0/sub/new.html",
                "demo/2.0/sub/new.html",
            ),
            (
                "demo/2.0/index.html",
                "guide/start.html",
                "demo/2.0/guide/start.html",
            ),
            ("index.html", "hello.html", "hello.html"),
        ] {
            let html = &site[alias];
            assert!(
                html.contains(&format!("content=\"0; url={href}\"")),
                "{html}"
            );
            assert!(
                html.contains(&format!(
                    "rel=\"canonical\" href=\"https://ex.org/{target}\""
                )),
                "{html}"
            );
        }
        assert!(site["sitemap-demo.xml"].contains("sub/new.html"));
        assert!(!site["sitemap-demo.xml"].contains("near.html"));
        assert!(site["404.html"].contains("<a href=\"/hello.html\">start page</a>"));

        // References resolve to the page itself, in text and navigation.
        let new = &site["demo/2.0/sub/new.html"];
        assert!(new.contains("<a href=\"new.html\">New</a>"), "{new}");
        assert!(
            new.contains("<a href=\"../guide/start.html\">Start</a>"),
            "{new}"
        );
        assert!(new.contains("<a href=\"new.html#f\">Near</a>"), "{new}");
        assert!(
            new.contains("<a href=\"new.html\" class=\"current\">New</a>"),
            "{new}"
        );
        assert!(site["hello.html"].contains("<a href=\"demo/2.0/guide/start.html\">Start</a>"));

        // The old version's page knows its successor, by way of the alias.
        let old = &site["demo/1.0/old.html"];
        assert!(old.contains("rel=\"canonical\" href=\"https://ex.org/demo/2.0/sub/new.html\""));
        assert!(
            old.contains("<a href=\"../2.0/sub/new.html\">2.0</a>"),
            "{old}"
        );

        // The site's own start page wins the site root, through an alias too.
        write_playbook(", start_page: 'demo::index.adoc'");
        let site = compose(&playbook, &ComposeOptions::default());
        assert!(site["index.html"].contains("url=demo/2.0/guide/start.html"));

        // An alias can't be a page, or be claimed twice.
        for (aliases, taken_by) in [
            ("sub/new.adoc", "2.0@demo:ROOT:page$sub/new.adoc"),
            ("old.adoc", "2.0@demo:ROOT:page$sub/new.adoc"),
            ("index.adoc", "2.0@demo:guide:page$start.adoc"),
        ] {
            page(
                "b",
                "ROOT/pages/z.adoc",
                &format!("= Z\n:page-aliases: {aliases}\n"),
            );
            let error = compose_site(&playbook, &ComposeOptions::default()).unwrap_err();
            let error = format!("{error:#}");
            assert!(
                error.contains(&format!("already leads to {taken_by}")),
                "{error}"
            );
        }

        std::fs::remove_dir_all(&base).ok();
    }

    /// A component's name or version can't lead out of the output directory.
    #[test]
    fn writes_only_inside_the_output_directory() {
        let base = std::env::temp_dir().join(format!("bokfell-inside-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let out = base.join("out");
        write_output(&out, "a/b.html", b"x").unwrap();
        for url in ["../b.html", "a/../../b.html", "/b.html"] {
            let error = write_output(&out, url, b"x").unwrap_err().to_string();
            assert!(error.contains("outside the output directory"), "{error}");
        }
        assert!(out.join("a/b.html").exists());
        assert!(!base.join("b.html").exists());
        std::fs::remove_dir_all(&base).ok();
    }

    /// Problems with aliases and start pages that only lose a redirect are
    /// warnings.
    #[test]
    fn reports_unusable_aliases_and_start_pages() {
        let base = std::env::temp_dir().join(format!("bokfell-bad-alias-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        write(
            &base.join("antora.yml"),
            "name: demo\nversion: ~\nstart_page: nope.adoc\n",
        );
        write(
            &base.join("modules/ROOT/pages/a.adoc"),
            "= A\n:page-aliases: image$x.png, dir/, _hidden.adoc, ..::out.adoc, \
             ..@out.adoc, x/../..:out.adoc, ..\\out.adoc, ../b\n",
        );
        let mut catalog = ContentCatalog::new();
        catalog.scan_source(&base).unwrap();
        let site = Pipeline::new(catalog, Vec::new()).render_site().unwrap();
        assert_eq!(
            site.start_page_warnings,
            ["~@demo: start page not found: nope.adoc"]
        );
        assert_eq!(
            site.pages[0].warnings,
            [
                "invalid page alias: image$x.png",
                "invalid page alias: dir/",
                "invalid page alias: _hidden.adoc",
                "invalid page alias: ..::out.adoc",
                "invalid page alias: ..@out.adoc",
                "invalid page alias: x/../..:out.adoc",
                "invalid page alias: ..\\out.adoc",
            ]
        );
        assert_eq!(site.aliases.len(), 1);
        assert_eq!(site.aliases[0].url, "demo/b.html");
        std::fs::remove_dir_all(&base).ok();
    }
}
