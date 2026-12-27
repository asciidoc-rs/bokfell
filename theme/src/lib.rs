//! Theming for the Bokfell documentation site generator.
//!
//! A theme wraps each page's embedded HTML in the site chrome: layout,
//! sidebar navigation, and stylesheet. The default theme is compiled into
//! the binary; a theme directory can override the layout template per file
//! (PLAN.md §5 — no Antora-style zip bundles).

mod highlight;

use std::path::Path;

use bokfell_model::{relative_url, NavItem, NavTree};
pub use highlight::highlight_rust_lines;
use minijinja::{context, Environment, Value};

/// The embedded default layout template.
const DEFAULT_LAYOUT: &str = include_str!("../templates/layout.html");

/// The embedded default stylesheet, published as `_/bokfell.css`.
const DEFAULT_CSS: &str = include_str!("../assets/bokfell.css");

/// The URL of the published stylesheet, relative to the site root.
const CSS_URL: &str = "_/bokfell.css";

/// The embedded overlay script (coverage shading and diff highlighting),
/// published as `_/bokfell-overlay.js`.
const OVERLAY_JS: &str = include_str!("../assets/bokfell-overlay.js");

/// The URL of the published overlay script, relative to the site root.
const OVERLAY_JS_URL: &str = "_/bokfell-overlay.js";

/// The embedded search client, published as `_/bokfell-search.js`.
const SEARCH_JS: &str = include_str!("../assets/bokfell-search.js");

/// The URL of the published search client, relative to the site root.
const SEARCH_JS_URL: &str = "_/bokfell-search.js";

/// Errors from theme loading or page composition.
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    /// A template failed to load or render.
    #[error("template error: {0}")]
    Template(#[from] minijinja::Error),

    /// A theme override file could not be read.
    #[error("cannot read theme file {path}: {source}")]
    Io {
        /// The file being read.
        path: String,
        /// The underlying I/O error.
        source: std::io::Error,
    },
}

/// Everything the layout needs to compose one page.
#[derive(Debug)]
pub struct PageContext<'a> {
    /// The site title.
    pub site_title: &'a str,
    /// The page's site-root-relative URL.
    pub url: &'a str,
    /// The page title as rendered inline HTML.
    pub title_html: Option<&'a str>,
    /// The page title as plain text.
    pub title_text: Option<&'a str>,
    /// The page's embedded (body-only) HTML. Its source blocks are
    /// highlighted when the page is composed.
    pub contents: &'a str,
    /// The component's navigation tree.
    pub nav: &'a NavTree,
    /// What the breadcrumbs, the previous and next links, and the on-page
    /// contents show in addition to `nav`.
    pub page_nav: PageNav<'a>,
    /// The `href` the site title links to (site-root-relative URL of the
    /// start page redirect).
    pub home_url: &'a str,
    /// The page's description, as plain text.
    pub description: Option<&'a str>,
    /// The web page to edit the page's source file on.
    pub edit_url: Option<&'a str>,
    /// The URL the site is published at, as the playbook states it.
    pub site_url: Option<&'a str>,
    /// The absolute URL search engines should index this page under.
    pub canonical_url: Option<&'a str>,
    /// The path the site is served under, with a trailing slash. When set,
    /// links are written from it rather than relative to the page, for a
    /// page that is served at any URL (the 404 page).
    pub root_path: Option<&'a str>,
    /// This page in every version of its component, highest first. The
    /// selector renders only when there is more than one entry.
    pub versions: &'a [VersionLink],
    /// The page's spec coverage, when coverage data covers it (PLAN.md
    /// §9.2). `None` renders no coverage badge.
    pub coverage: Option<CoverageView>,
    /// What changed on this page relative to its diff base (PLAN.md
    /// §9.1). `None` renders no diff badge.
    pub diff: Option<DiffView>,
    /// The combined JSON payload for the client overlay script: the
    /// block-pairing selector plus whichever of the coverage/diff block
    /// arrays this page carries. Must be safe to embed in a `<script>`
    /// element (serialize `<` escaped). `None` renders no payload or
    /// script.
    pub overlay_json: Option<String>,
}

impl PageContext<'_> {
    /// The `href` from this page to a site-root-relative URL.
    fn href(&self, target: &str) -> String {
        match self.root_path {
            Some(root) => format!("{root}{target}"),
            None => relative_url(self.url, target),
        }
    }
}

/// The navigation aids of one page. The default has none of them.
#[derive(Clone, Copy, Debug, Default)]
pub struct PageNav<'a> {
    /// The title of the page's component, which the breadcrumbs start with.
    /// `None` renders no breadcrumbs, and no previous or next link.
    pub component_title: Option<&'a str>,
    /// The site-root-relative URL of the component version's start page.
    pub component_url: Option<&'a str>,
    /// The label for a page that is not in the navigation, as plain text.
    pub nav_text: Option<&'a str>,
    /// The `page-pagination` attribute, when set. The default layout shows
    /// no previous or next link without it, only one of them for `prev` or
    /// `next`, and both for any other value.
    pub pagination: Option<&'a str>,
    /// Nested `<ul>` lists that link to the page's sections.
    pub toc_html: Option<&'a str>,
    /// The heading for `toc_html`, when not "Contents".
    pub toc_title: Option<&'a str>,
}

/// A labelled link of the breadcrumbs or the pagination.
#[derive(Clone, Debug)]
struct PageLink {
    text: String,
    /// The escaped `href`; `None` for an unlinked label.
    href: Option<String>,
}

impl From<PageLink> for Value {
    fn from(link: PageLink) -> Self {
        context! { text => link.text, href => link.href }
    }
}

/// The change summary of one page relative to its diff base (PLAN.md
/// §9.1).
#[derive(Clone, Debug)]
pub struct DiffView {
    /// What the page is compared against (a version label or base ref).
    pub base_label: String,
    /// The page does not exist in the base at all.
    pub new_page: bool,
    /// Count of added blocks.
    pub added: usize,
    /// Count of removed blocks.
    pub removed: usize,
    /// Count of edited blocks.
    pub edited: usize,
    /// Site-root-relative URL of the site's what-changed index.
    pub changes_url: String,
}

/// The spec-coverage presentation of one page (PLAN.md §9.2, RFC 0001
/// §3): the five-way block breakdown plus the out-of-scope count shown
/// beside it.
#[derive(Clone, Debug, Default)]
pub struct CoverageView {
    /// The headline percentage: verified blocks over the denominator
    /// (verified + planned + uncovered + unclassified).
    pub percent: u32,
    /// Verified blocks.
    pub verified: usize,
    /// Planned blocks.
    pub planned: usize,
    /// Uncovered blocks.
    pub uncovered: usize,
    /// Unclassified blocks.
    pub unclassified: usize,
    /// Out-of-scope blocks (outside the denominator).
    pub out_of_scope: usize,
    /// Non-normative blocks (outside the denominator).
    pub non_normative: usize,
    /// Site-root-relative URL of the coverage dashboard page.
    pub dashboard_url: String,
}

/// The badge color band for a coverage percentage
/// (`high` ≥ 90, `mid` ≥ 50, `low` below).
pub fn coverage_level(percent: u32) -> &'static str {
    match percent {
        90.. => "high",
        50.. => "mid",
        _ => "low",
    }
}

/// One entry of the page-version selector.
#[derive(Clone, Debug)]
pub struct VersionLink {
    /// Display label (the display version, version, or `default`).
    pub label: String,
    /// Site-root-relative URL of this page in that version, when the page
    /// exists there.
    pub url: Option<String>,
    /// Whether this entry is the version being viewed.
    pub current: bool,
}

/// A loaded theme.
pub struct Theme {
    env: Environment<'static>,
}

impl Theme {
    /// Loads the built-in default theme.
    pub fn default_theme() -> Result<Self, ThemeError> {
        Self::load(None)
    }

    /// Loads the default theme with per-file overrides from a theme
    /// directory: a `layout.html` there replaces the built-in layout.
    pub fn load(overrides: Option<&Path>) -> Result<Self, ThemeError> {
        let mut env = Environment::new();

        let layout = match overrides.map(|dir| dir.join("layout.html")) {
            Some(path) if path.is_file() => {
                std::fs::read_to_string(&path).map_err(|source| ThemeError::Io {
                    path: path.display().to_string(),
                    source,
                })?
            }
            _ => DEFAULT_LAYOUT.to_string(),
        };
        env.add_template_owned("layout.html", layout)?;

        Ok(Theme { env })
    }

    /// Composes one page into a complete HTML document.
    pub fn compose_page(&self, ctx: &PageContext<'_>) -> Result<String, ThemeError> {
        let template = self.env.get_template("layout.html")?;
        let links = page_links(ctx);

        let html = template.render(context! {
            bokfell_version => env!("CARGO_PKG_VERSION"),
            site => context! { title => ctx.site_title, url => ctx.site_url },
            page => context! {
                title_html => ctx.title_html,
                title_text => ctx.title_text,
                description => ctx.description,
                contents => &*highlight::highlight_code_blocks(ctx.contents),
                url => ctx.url,
                breadcrumbs => links.breadcrumbs,
                previous => links.previous,
                next => links.next,
                pagination => ctx.page_nav.pagination,
                toc_html => ctx.page_nav.toc_html,
                toc_title => ctx.page_nav.toc_title.unwrap_or("Contents"),
            },
            nav_html => nav_html(ctx),
            versions_html => versions_html(ctx),
            css_href => escape_html(&ctx.href(CSS_URL)),
            home_href => escape_html(&ctx.href(ctx.home_url)),
            edit_href => ctx.edit_url.map(escape_html),
            canonical_href => ctx.canonical_url.map(escape_html),
            coverage => ctx.coverage.as_ref().map(|cov| context! {
                percent => cov.percent,
                verified => cov.verified,
                planned => cov.planned,
                uncovered => cov.uncovered,
                unclassified => cov.unclassified,
                out_of_scope => cov.out_of_scope,
                non_normative => cov.non_normative,
                denominator => cov.verified + cov.planned + cov.uncovered + cov.unclassified,
                level => coverage_level(cov.percent),
                dashboard_href =>
                    escape_html(&ctx.href(&cov.dashboard_url)),
            }),
            diff => ctx.diff.as_ref().map(|diff| context! {
                base_label => diff.base_label.clone(),
                new_page => diff.new_page,
                added => diff.added,
                removed => diff.removed,
                edited => diff.edited,
                changes_href =>
                    escape_html(&ctx.href(&diff.changes_url)),
            }),
            overlay_json => ctx.overlay_json.clone(),
            overlay_script_href =>
                escape_html(&ctx.href(OVERLAY_JS_URL)),
            search_script_href =>
                escape_html(&ctx.href(SEARCH_JS_URL)),
        })?;

        Ok(html)
    }

    /// The theme's static assets as `(site-root-relative path, bytes)`.
    pub fn assets(&self) -> Vec<(String, Vec<u8>)> {
        vec![
            (CSS_URL.to_string(), DEFAULT_CSS.as_bytes().to_vec()),
            (OVERLAY_JS_URL.to_string(), OVERLAY_JS.as_bytes().to_vec()),
            (SEARCH_JS_URL.to_string(), SEARCH_JS.as_bytes().to_vec()),
        ]
    }

    /// A minimal redirect page (used for the site root → start page hop).
    /// `canonical_url` is the target's absolute URL, when known.
    pub fn redirect_page(target_href: &str, canonical_url: Option<&str>) -> String {
        let escaped = escape_html(target_href);
        let canonical = canonical_url
            .map(|url| format!("<link rel=\"canonical\" href=\"{}\">\n", escape_html(url)))
            .unwrap_or_default();
        format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
             {canonical}\
             <meta http-equiv=\"refresh\" content=\"0; url={escaped}\">\n\
             <title>Redirect</title>\n</head>\n\
             <body><a href=\"{escaped}\">Redirecting…</a></body>\n</html>\n"
        )
    }
}

/// The links around one page.
#[derive(Default)]
struct PageLinks {
    breadcrumbs: Vec<PageLink>,
    previous: Option<PageLink>,
    next: Option<PageLink>,
}

/// Derives the breadcrumbs and the previous and next links, by Antora's
/// rules. A page that is not in the navigation is a breadcrumb of its own
/// below the component. The component's start page needs no entry to lead on
/// to the first page of the navigation, or back from it.
fn page_links(ctx: &PageContext<'_>) -> PageLinks {
    let Some(component_title) = ctx.page_nav.component_title else {
        return PageLinks::default();
    };
    let link = |text: &str, url: Option<&str>| PageLink {
        text: text.to_string(),
        href: url.map(|url| escape_html(&ctx.href(url))),
    };
    let item_link = |item: &NavItem| link(&item.text, item.url.as_deref().filter(|_| item.is_page));

    let start_url = ctx.page_nav.component_url;
    let at_start = start_url == Some(ctx.url);
    let component = || link(component_title, start_url);

    let mut links = match ctx.nav.locate(ctx.url) {
        Some(position) => PageLinks {
            breadcrumbs: position.trail.into_iter().map(item_link).collect(),
            previous: position
                .previous
                .map(item_link)
                .or_else(|| (!at_start && start_url.is_some()).then(component)),
            next: position.next.map(item_link),
        },
        None => PageLinks {
            breadcrumbs: ctx
                .page_nav
                .nav_text
                .map(|text| link(text, Some(ctx.url)))
                .into_iter()
                .collect(),
            previous: None,
            next: ctx
                .nav
                .first_page_after(ctx.url)
                .filter(|_| at_start)
                .map(item_link),
        },
    };

    // Navigation often starts with an entry named like the component.
    if links
        .breadcrumbs
        .first()
        .is_some_and(|first| first.text != component_title)
    {
        links.breadcrumbs.insert(0, component());
    }
    links
}

/// Renders the page-version selector: nothing for a single version, else
/// one link (or unlinked label) per version, current marked.
fn versions_html(ctx: &PageContext<'_>) -> String {
    let versions = ctx.versions;
    if versions.len() < 2 {
        return String::new();
    }

    let mut out = String::from("<nav class=\"page-versions\" aria-label=\"Versions\">");
    for link in versions {
        let label = escape_html(&link.label);
        match (&link.url, link.current) {
            (Some(url), false) => {
                out.push_str(&format!(
                    "<a href=\"{}\">{label}</a>",
                    escape_html(&ctx.href(url))
                ));
            }
            (Some(_), true) => {
                out.push_str(&format!("<span class=\"current\">{label}</span>"));
            }
            (None, _) => {
                out.push_str(&format!(
                    "<span class=\"missing\" title=\"This page does not exist in this version\">{label}</span>"
                ));
            }
        }
    }
    out.push_str("</nav>");
    out
}

/// Renders a navigation tree as nested `<ul>` lists with URLs relativized
/// to the current page.
fn nav_html(ctx: &PageContext<'_>) -> String {
    let mut out = String::new();
    if !ctx.nav.items.is_empty() {
        render_items(&ctx.nav.items, ctx, &mut out);
    }
    out
}

fn render_items(items: &[NavItem], ctx: &PageContext<'_>, out: &mut String) {
    out.push_str("<ul>\n");
    for item in items {
        out.push_str("<li>");
        match &item.url {
            Some(url) if url.contains("://") => {
                out.push_str(&format!(
                    "<a href=\"{}\">{}</a>",
                    escape_html(url),
                    escape_html(&item.text)
                ));
            }
            Some(url) => {
                // A link to a section of the page is a link to the page.
                let path = url.split_once('#').map_or(url.as_str(), |(path, _)| path);
                let class = if path == ctx.url {
                    " class=\"current\""
                } else {
                    ""
                };
                out.push_str(&format!(
                    "<a href=\"{}\"{class}>{}</a>",
                    escape_html(&ctx.href(url)),
                    escape_html(&item.text)
                ));
            }
            None => {
                out.push_str(&format!(
                    "<span class=\"nav-heading\">{}</span>",
                    escape_html(&item.text)
                ));
            }
        }
        if !item.children.is_empty() {
            out.push('\n');
            render_items(&item.children, ctx, out);
        }
        out.push_str("</li>\n");
    }
    out.push_str("</ul>\n");
}

/// Escapes `&`, `<`, `>`, and `"` for embedding text in HTML (element
/// content or a double-quoted attribute).
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The no-op claim marker (RFC 0001 §4): this crate's tests claim the
    /// RFC blocks they exercise.
    macro_rules! verifies {
        ($($tt:tt)*) => {};
    }

    fn item(text: &str, url: Option<&str>, children: Vec<NavItem>) -> NavItem {
        NavItem {
            html: String::new(),
            text: text.to_string(),
            url: url.map(str::to_string),
            is_page: url.is_some_and(|url| !url.contains("://")),
            children,
        }
    }

    #[test]
    fn composes_a_page_with_nav() {
        let theme = Theme::default_theme().unwrap();
        let nav = NavTree {
            items: vec![
                item("Start", Some("html5/index.html"), Vec::new()),
                item(
                    "API",
                    None,
                    vec![
                        item("Options", Some("html5/api/options.html"), Vec::new()),
                        item("Safety", Some("html5/api/options.html#safe"), Vec::new()),
                    ],
                ),
            ],
        };

        let html = theme
            .compose_page(&PageContext {
                site_title: "AsciiDoc HTML5",
                url: "html5/api/options.html",
                title_html: Some("Options &amp; <code>Options</code>"),
                title_text: Some("Options"),
                contents: "<div class=\"paragraph\"><p>Body.</p></div>",
                nav: &nav,
                page_nav: PageNav::default(),
                home_url: "index.html",
                description: None,
                edit_url: None,
                site_url: None,
                canonical_url: None,
                root_path: None,
                versions: &[],
                coverage: None,
                diff: None,
                overlay_json: None,
            })
            .unwrap();

        assert!(html.contains("<title>Options :: AsciiDoc HTML5</title>"));
        assert!(html.contains("Options &amp; <code>Options</code>"));
        assert!(html.contains("<p>Body.</p>"));

        // Nav links are relativized to the page and the current page is
        // marked.
        assert!(html.contains("<a href=\"../index.html\">Start</a>"));
        assert!(html.contains("<a href=\"options.html\" class=\"current\">Options</a>"));
        assert!(html.contains("<a href=\"options.html#safe\" class=\"current\">Safety</a>"));
        assert!(html.contains("<span class=\"nav-heading\">API</span>"));

        // The stylesheet link climbs to the site root.
        assert!(html.contains("href=\"../../_/bokfell.css\""));

        // No overlays → no badges, payload, or overlay script.
        assert!(!html.contains("page-overlays"));
        assert!(!html.contains("bokfell-overlay-data"));
        assert!(!html.contains("bokfell-overlay.js"));
    }

    /// Composes the page at `url` of a component that starts at
    /// `c/index.html`.
    fn compose_with_nav(url: &str, nav: &NavTree, page_nav: PageNav<'_>) -> String {
        Theme::default_theme()
            .unwrap()
            .compose_page(&PageContext {
                site_title: "Site",
                url,
                title_html: None,
                title_text: None,
                contents: "",
                nav,
                page_nav: PageNav {
                    component_title: Some("C & D"),
                    component_url: Some("c/index.html"),
                    nav_text: Some("Page <x>"),
                    ..page_nav
                },
                home_url: "index.html",
                description: None,
                edit_url: None,
                site_url: None,
                canonical_url: None,
                root_path: None,
                versions: &[],
                coverage: None,
                diff: None,
                overlay_json: None,
            })
            .unwrap()
    }

    /// The part of `html` between two markers, without line breaks.
    fn between(html: &str, start: &str, end: &str) -> String {
        let (_, rest) = html.split_once(start).unwrap_or_default();
        let (part, _) = rest.split_once(end).unwrap_or_default();
        part.lines().map(str::trim).collect()
    }

    fn sample_nav() -> NavTree {
        NavTree {
            items: vec![item(
                "Group & co",
                None,
                vec![
                    item("One", Some("c/m/one.html"), Vec::new()),
                    item("Two", Some("c/two.html#part"), Vec::new()),
                ],
            )],
        }
    }

    #[test]
    fn breadcrumbs_follow_the_navigation() {
        let crumbs = |url: &str, nav: &NavTree| {
            let html = compose_with_nav(url, nav, PageNav::default());
            between(&html, "<ol>", "</ol>")
        };
        assert_eq!(
            crumbs("c/m/one.html", &sample_nav()),
            "<li><a href=\"../index.html\">C &amp; D</a></li>\
             <li>Group &amp; co</li>\
             <li><a href=\"one.html\" aria-current=\"page\">One</a></li>"
        );
        assert_eq!(
            crumbs("c/orphan.html", &sample_nav()),
            "<li><a href=\"index.html\">C &amp; D</a></li>\
             <li><a href=\"orphan.html\" aria-current=\"page\">Page &lt;x&gt;</a></li>"
        );

        // An entry named like the component stands for it.
        let nav = NavTree {
            items: vec![item("C & D", Some("c/index.html"), Vec::new())],
        };
        assert_eq!(
            crumbs("c/index.html", &nav),
            "<li><a href=\"index.html\" aria-current=\"page\">C &amp; D</a></li>"
        );
    }

    #[test]
    fn pagination_follows_the_attribute() {
        let links = |url: &str, pagination: Option<&str>| {
            let page_nav = PageNav {
                pagination,
                ..Default::default()
            };
            let html = compose_with_nav(url, &sample_nav(), page_nav);
            between(&html, "aria-label=\"Pagination\">", "</nav>")
        };
        let prev = "<a class=\"prev\" rel=\"prev\" href=\"../index.html\">C &amp; D</a>";
        let next = "<a class=\"next\" rel=\"next\" href=\"../two.html#part\">Two</a>";
        let both = format!("{prev}{next}");
        for (pagination, expected) in [
            (None, ""),
            (Some(""), both.as_str()),
            (Some("prev"), prev),
            (Some("next"), next),
        ] {
            assert_eq!(links("c/m/one.html", pagination), expected);
        }

        // The last page, the start page, and a page outside the navigation.
        assert_eq!(
            links("c/two.html", Some("")),
            "<a class=\"prev\" rel=\"prev\" href=\"m/one.html\">One</a>"
        );
        assert_eq!(links("c/two.html", Some("next")), "");
        assert_eq!(
            links("c/index.html", Some("")),
            "<a class=\"next\" rel=\"next\" href=\"m/one.html\">One</a>"
        );
        let orphan = PageNav {
            pagination: Some(""),
            ..Default::default()
        };
        assert!(!compose_with_nav("c/orphan.html", &sample_nav(), orphan).contains("pagination"));
    }

    #[test]
    fn contents_list_only_for_pages_with_sections() {
        let toc = |toc_html, toc_title| PageNav {
            toc_html,
            toc_title,
            ..Default::default()
        };
        let list = "<ul class=\"sectlevel1\"></ul>";
        let html = compose_with_nav("c/a.html", &sample_nav(), toc(Some(list), None));
        assert!(html.contains("<main class=\"doc has-toc\">"));
        assert!(html.contains(">Contents</p>"));
        assert!(html.contains(list));
        let html = compose_with_nav("c/a.html", &sample_nav(), toc(Some(list), Some("Here")));
        assert!(html.contains(">Here</p>"));
        let html = compose_with_nav("c/a.html", &sample_nav(), toc(None, Some("Here")));
        assert!(!html.contains("page-toc") && !html.contains("has-toc"));
    }

    #[test]
    fn composes_the_overlay_badges_and_payload() {
        verifies!(
            "docs/modules/rfcs/pages/0001-spec-coverage.adoc",
            "*Overlay.* The PLAN.md §9.2 toggle gains the five-state palette: `verified` plain/green, `planned` amber with the ticket link, `uncovered` and `unclassified` red-family (distinct hatching), `out-of-scope` dimmed with a scope badge; `non-normative` dimmed as today."
        );
        let theme = Theme::default_theme().unwrap();
        let html = theme
            .compose_page(&PageContext {
                site_title: "Demo",
                url: "demo/guide/page.html",
                title_html: None,
                title_text: Some("Page"),
                contents: "<div class=\"paragraph\"><p>Body.</p></div>",
                nav: &NavTree::default(),
                page_nav: PageNav::default(),
                home_url: "index.html",
                description: None,
                edit_url: None,
                site_url: None,
                canonical_url: None,
                root_path: None,
                versions: &[],
                coverage: Some(CoverageView {
                    percent: 67,
                    verified: 2,
                    planned: 1,
                    uncovered: 0,
                    unclassified: 0,
                    out_of_scope: 3,
                    non_normative: 4,
                    dashboard_url: "coverage.html".to_string(),
                }),
                diff: Some(DiffView {
                    base_label: "1.3".to_string(),
                    new_page: false,
                    added: 1,
                    removed: 2,
                    edited: 3,
                    changes_url: "whats-changed.html".to_string(),
                }),
                overlay_json: Some(
                    "{\"selector\":\".paragraph\",\"coverage\":[\"verified\"],\"diff\":[null]}"
                        .to_string(),
                ),
            })
            .unwrap();

        // Coverage badge with the mid-band color class and the dashboard
        // link, relativized from the page.
        assert!(html.contains("coverage-badge cov-mid"), "html: {html}");
        assert!(html.contains(">67% verified</button>"));
        assert!(html.contains("2 verified, 1 planned, 0 uncovered, 0 unclassified of 3 normative blocks; 3 out of scope"), "html: {html}");
        assert!(html.contains("<a href=\"../../coverage.html\">all pages</a>"));

        // Diff badge with the base label, counts in the tooltip, and the
        // what-changed link.
        assert!(html.contains(">Changed since 1.3</button>"));
        assert!(html.contains("1 added, 3 edited, 2 removed blocks vs 1.3"));
        assert!(html.contains("<a href=\"../../whats-changed.html\">what changed</a>"));

        // The JSON payload is embedded verbatim and the overlay script is
        // referenced relative to the page.
        assert!(html.contains(
            "<script type=\"application/json\" id=\"bokfell-overlay-data\">\
             {\"selector\":\".paragraph\",\"coverage\":[\"verified\"],\"diff\":[null]}</script>"
        ));
        assert!(html.contains("<script src=\"../../_/bokfell-overlay.js\" defer></script>"));

        // The script ships as a theme asset, and the stylesheet carries
        // the five-state palette plus the dimmed non-normative rule.
        assert!(theme
            .assets()
            .iter()
            .any(|(url, _)| url == "_/bokfell-overlay.js"));
        for state in [
            "verified",
            "planned",
            "uncovered",
            "unclassified",
            "out-of-scope",
            "non-normative",
        ] {
            assert!(
                DEFAULT_CSS.contains(&format!("[data-coverage=\"{state}\"]")),
                "no palette rule for {state}"
            );
        }
        assert!(DEFAULT_CSS.contains("content: \"out of scope\""));
    }

    #[test]
    fn new_page_diff_badge() {
        let theme = Theme::default_theme().unwrap();
        let html = theme
            .compose_page(&PageContext {
                site_title: "Demo",
                url: "demo/page.html",
                title_html: None,
                title_text: Some("Page"),
                contents: "<div class=\"paragraph\"><p>Body.</p></div>",
                nav: &NavTree::default(),
                page_nav: PageNav::default(),
                home_url: "index.html",
                description: None,
                edit_url: None,
                site_url: None,
                canonical_url: None,
                root_path: None,
                versions: &[],
                coverage: None,
                diff: Some(DiffView {
                    base_label: "1.0".to_string(),
                    new_page: true,
                    added: 1,
                    removed: 0,
                    edited: 0,
                    changes_url: "whats-changed.html".to_string(),
                }),
                overlay_json: Some(
                    "{\"selector\":\".paragraph\",\"diff\":[\"added\"]}".to_string(),
                ),
            })
            .unwrap();

        assert!(html.contains(">New since 1.0</button>"), "html: {html}");
        assert!(html.contains("does not exist in 1.0"));
        assert!(!html.contains("coverage-badge"));
    }

    #[test]
    fn coverage_levels_band_correctly() {
        assert_eq!(coverage_level(100), "high");
        assert_eq!(coverage_level(90), "high");
        assert_eq!(coverage_level(89), "mid");
        assert_eq!(coverage_level(50), "mid");
        assert_eq!(coverage_level(49), "low");
        assert_eq!(coverage_level(0), "low");
    }

    #[test]
    fn redirect_page_escapes_target() {
        let page = Theme::redirect_page("a&b.html", None);
        assert!(page.contains("url=a&amp;b.html"));
        assert!(!page.contains("canonical"));

        let page = Theme::redirect_page("a&b.html", Some("https://ex.org/a&b.html"));
        assert!(page.contains("<link rel=\"canonical\" href=\"https://ex.org/a&amp;b.html\">"));
    }
}
