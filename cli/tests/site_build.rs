//! End-to-end pipeline test: a small fixture component goes through
//! catalog → render → theme, and the composed pages carry resolved
//! cross-references, includes, navigation, and assets.

use std::{path::PathBuf, sync::Arc};

use bokfell_coverage::{BlockState, CoverageData, CoverageScope};
use bokfell_model::{ContentCatalog, Family};
use bokfell_render::Pipeline;
use bokfell_theme::{PageContext, PageNav, Theme};

fn write(path: &std::path::Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn fixture_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bokfell-e2e-{tag}-{}", std::process::id()));

    write(
        &dir.join("antora.yml"),
        "name: demo\n\
         title: Demo Docs\n\
         version: ~\n\
         nav:\n\
         - modules/ROOT/nav.adoc\n",
    );
    write(
        &dir.join("modules/ROOT/nav.adoc"),
        "* xref:index.adoc[]\n\
         * Guides\n\
         ** xref:guide:setup.adoc[Setup]\n",
    );
    write(
        &dir.join("modules/ROOT/pages/index.adoc"),
        "= Demo Home\n\
         :navtitle: Home\n\
         \n\
         See xref:guide:setup.adoc[] and xref:guide:setup.adoc#deeper[the details].\n\
         \n\
         include::partial$shared.adoc[]\n",
    );
    write(
        &dir.join("modules/ROOT/partials/shared.adoc"),
        "A shared sentence.\n",
    );
    write(
        &dir.join("modules/guide/pages/setup.adoc"),
        "= Setting Up\n\
         \n\
         Back to xref:ROOT:index.adoc[].\n\
         \n\
         [#deeper]\n\
         == Deeper Section\n\
         \n\
         image::diagram.png[A diagram]\n",
    );
    std::fs::create_dir_all(dir.join("modules/guide/images")).unwrap();
    std::fs::write(dir.join("modules/guide/images/diagram.png"), b"png").unwrap();

    dir
}

#[test]
fn builds_a_cross_referenced_site() {
    let root = fixture_root("main");

    let mut catalog = ContentCatalog::new();
    catalog.scan_source(&root).unwrap();
    let pipeline = Pipeline::new(catalog, Vec::new());
    let site = pipeline.render_site().unwrap();

    assert_eq!(site.pages.len(), 2);
    let index = site
        .pages
        .iter()
        .find(|p| p.url == "demo/index.html")
        .expect("index page rendered");
    let setup = site
        .pages
        .iter()
        .find(|p| p.url == "demo/guide/setup.html")
        .expect("setup page rendered");

    for page in &site.pages {
        assert!(
            page.warnings.is_empty(),
            "unexpected warnings on {}: {:?}",
            page.url,
            page.warnings
        );
    }

    assert!(site.nav_warnings.is_empty(), "{:?}", site.nav_warnings);

    // Cross-module xref with default text (the target's title) and with a
    // fragment (the fragment target's reference text).
    assert!(
        index
            .contents
            .contains("<a href=\"guide/setup.html\">Setting Up</a>"),
        "index contents: {}",
        index.contents
    );
    assert!(index
        .contents
        .contains("<a href=\"guide/setup.html#deeper\">the details</a>"));

    // The include was served from the partials family.
    assert!(index.contents.contains("A shared sentence."));

    // Rendered blocks carry data-source-line anchors (asciidoc-html5
    // 0.2.2), and they line up with the overlay walk's block lines.
    assert!(
        index.contents.contains("data-source-line=\"4\""),
        "contents: {}",
        index.contents
    );
    assert_eq!(index.block_lines.len(), 2);
    assert_eq!(index.block_lines[0], 4);

    // The reverse xref climbs out of the module directory.
    assert!(setup
        .contents
        .contains("<a href=\"../index.html\">Demo Home</a>"));

    // The image resolves through the module's published _images directory.
    assert!(setup.contents.contains("src=\"_images/diagram.png\""));

    // The image itself is a publishable file.
    let image = pipeline
        .catalog()
        .files_of(Family::Image)
        .next()
        .expect("image cataloged");
    assert_eq!(image.url.as_deref(), Some("demo/guide/_images/diagram.png"));

    // Navigation: explicit text, navtitle fallback, nesting.
    let (_, nav) = &site.navs[0];
    assert_eq!(nav.items.len(), 2);
    assert_eq!(nav.items[0].text, "Home");
    assert_eq!(nav.items[0].url.as_deref(), Some("demo/index.html"));
    assert_eq!(nav.items[1].text, "Guides");
    assert_eq!(nav.items[1].url, None);
    assert_eq!(nav.items[1].children[0].text, "Setup");
    assert_eq!(
        nav.items[1].children[0].url.as_deref(),
        Some("demo/guide/setup.html")
    );

    // Theme composition ties it together.
    let theme = Theme::default_theme().unwrap();
    let html = theme
        .compose_page(&PageContext {
            site_title: "Demo",
            url: &setup.url,
            title_html: setup.title_html.as_deref(),
            title_text: setup.title_text.as_deref(),
            contents: &setup.contents,
            nav,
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
    assert!(html.contains("<title>Setting Up :: Demo</title>"));
    assert!(html.contains("<a href=\"setup.html\" class=\"current\">Setup</a>"));
    assert!(html.contains("href=\"../../_/bokfell.css\""));

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn resolves_antora_links_and_attributes() {
    let base = std::env::temp_dir().join(format!("bokfell-e2e-links-{}", std::process::id()));
    std::fs::remove_dir_all(&base).ok();
    for (dir, version, title) in [("v1", "1.0", "Old Title"), ("v2", "2.0", "New Title")] {
        let root = base.join(dir);
        write(
            &root.join("antora.yml"),
            &format!(
                "name: demo\ntitle: {title}\nversion: '{version}'\n\
                 nav:\n- modules/ROOT/nav.adoc\n"
            ),
        );
        write(
            &root.join("modules/ROOT/nav.adoc"),
            "* xref:sub/page.adoc#part[Part & (C) &#167; {amp} *bold*]\n* xref:gone.adoc[]\n\
             * xref:q.adoc[]\n* xref:n.adoc[]\n",
        );
        write(
            &root.join("modules/ROOT/pages/sub/page.adoc"),
            "= Page\n\n\
             version={page-version},{page-component-version},{page-component-display-version}\n\n\
             latest={page-component-latest-version} title={page-component-title}\n\n\
             ifdef::page-component-version-is-latest[is the latest]\n\n\
             path={page-relative-src-path}\n\n\
             link:{attachmentsdir}/data.zip[Data]\n\n\
             include::{partialsdir}/note.adoc[]\n\n\
             xref:attachment$data.zip[]\n\n\
             xref:missing.adoc[] xref:missing.adoc[again] xref:other:page.adoc#x[Other]\n\n\
             <<part>> <<#part>> xref:sub/page.adoc#part[self] xref:./../sub/page.adoc[up]\n\n\
             xref:_private.adoc[private] xref:q.adoc[]\n\n\
             image::here.png[]\n\nimage:nope.png[] image:other:nope.png[]\n\n\
             image::ROOT:here.png[]\n\nimage::../here.png[]\n\nimage::https://example.org/a.png[]\n\n\
             image::api:a_b-c.png[]\n\nInline image:demo:api:a_b-c.png[] image:api:a_b-c.png[Mine]\n\n\
             image:a&b.png[]\n\n\
             [#part]\n== Part\n\nText.\n",
        );
        write(
            &root.join("modules/ROOT/pages/q.adoc"),
            "= Q & ``A``s\n\nText.\n",
        );
        write(
            &root.join("modules/ROOT/pages/n.adoc"),
            "= N\n:navtitle: Nuts & Bolts\n\nText.\n",
        );
        write(&root.join("modules/ROOT/pages/_private.adoc"), "= Hidden\n");
        write(&root.join("modules/ROOT/partials/note.adoc"), "A note.\n");
        write(&root.join("modules/ROOT/attachments/data.zip"), "zip");
        write(&root.join("modules/ROOT/images/here.png"), "png");
        write(&root.join("modules/ROOT/images/a&b.png"), "png");
        write(&root.join("modules/api/images/a_b-c.png"), "png");
    }

    let mut catalog = ContentCatalog::new();
    catalog.scan_source(&base.join("v1")).unwrap();
    catalog.scan_source(&base.join("v2")).unwrap();
    let site = Pipeline::new(catalog, Vec::new()).render_site().unwrap();
    let page = |url: &str| site.pages.iter().find(|p| p.url == url).unwrap();
    let old = page("demo/1.0/sub/page.html");
    let new = page("demo/2.0/sub/page.html");

    for expected in [
        "version=1.0,1.0,1.0",
        // The component's title is its latest version's.
        "latest=2.0 title=New Title",
        "path=sub/page.adoc",
        "<a href=\"../_attachments/data.zip\">Data</a>",
        "A note.",
        "<a href=\"../_attachments/data.zip\">attachment$data.zip</a>",
        "<a href=\"page.html\">up</a>",
        "<img src=\"../_images/here.png\" alt=\"here\">",
        "<img src=\"../api/_images/a_b-c.png\" alt=\"a b c\">",
        // Without a version, a component coordinate means the latest one.
        "Inline <span class=\"image\"><img src=\"../../2.0/api/_images/a_b-c.png\" alt=\"a b c\"></span>",
        "<img src=\"../api/_images/a_b-c.png\" alt=\"Mine\">",
        "<img src=\"../_images/a&amp;b.png\"",
        "<img src=\"https://example.org/a.png\" alt=\"a\">",
        // A broken target stays as written.
        "<img src=\"other:nope.png\" alt=\"nope\">",
    ] {
        assert!(
            old.contents.contains(expected),
            "{expected}: {}",
            old.contents
        );
    }
    assert!(!old.contents.contains("is the latest"));
    assert!(new.contents.contains("is the latest"));

    // Each broken target is reported once; in-page ones are not broken.
    assert_eq!(
        old.warnings,
        [
            "image not found: nope.png",
            "image not found: other:nope.png",
            "unresolved reference: missing.adoc",
            "unresolved reference: other:page.adoc#x",
            "unresolved reference: _private.adoc",
        ]
    );

    let (_, nav) = &site.navs[0];
    assert_eq!(
        nav.items[0].url.as_deref(),
        Some("demo/1.0/sub/page.html#part")
    );
    // Labels and titles are plain text; the theme escapes them.
    assert_eq!(nav.items[0].text, "Part & © § & bold");
    assert_eq!(nav.items[2].text, "Q & As");
    assert_eq!(nav.items[3].text, "Nuts & Bolts");
    let q = page("demo/1.0/q.html");
    assert_eq!(q.title_text.as_deref(), Some("Q & As"));
    assert!(old
        .contents
        .contains("<a href=\"../q.html\">Q &amp; <code>A</code>s</a>"));
    assert_eq!(nav.items[1].text, "gone.adoc");
    assert_eq!(nav.items[1].url, None);
    assert_eq!(
        site.nav_warnings,
        [
            "1.0@demo:ROOT:nav$modules/ROOT/nav.adoc: unresolved reference: gone.adoc",
            "2.0@demo:ROOT:nav$modules/ROOT/nav.adoc: unresolved reference: gone.adoc",
        ]
    );

    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn assembles_a_component_version_from_two_sources() {
    let first = fixture_root("distributed-a");
    let second = std::env::temp_dir().join(format!("bokfell-e2e-dist-b-{}", std::process::id()));
    write(&second.join("antora.yml"), "name: demo\nversion: ~\n");
    write(
        &second.join("modules/extra/pages/more.adoc"),
        "= More\n\nSee xref:ROOT:index.adoc[].\n\ninclude::page$_shared.adoc[]\n",
    );
    write(
        &second.join("modules/extra/pages/_shared.adoc"),
        "From a private page.\n",
    );

    let mut catalog = ContentCatalog::new();
    catalog.scan_source(&first).unwrap();
    catalog.scan_source(&second).unwrap();
    let site = Pipeline::new(catalog, Vec::new()).render_site().unwrap();

    // One component version, so one navigation tree; the private page is
    // included but not published.
    assert_eq!(site.navs.len(), 1);
    assert_eq!(site.navs[0].1.items.len(), 2);
    assert_eq!(site.pages.len(), 3);
    let more = site
        .pages
        .iter()
        .find(|p| p.url == "demo/extra/more.html")
        .expect("page of the second source rendered");
    assert!(more.warnings.is_empty(), "{:?}", more.warnings);
    assert!(more
        .contents
        .contains("<a href=\"../index.html\">Demo Home</a>"));
    assert!(more.contents.contains("From a private page."));

    std::fs::remove_dir_all(&first).ok();
    std::fs::remove_dir_all(&second).ok();
}

#[test]
fn reports_problems_but_not_low_severity_diagnostics() {
    let root = fixture_root("warnings");

    // Same base name as the ROOT module's index page: each page must still
    // trace to its own file.
    write(
        &root.join("modules/guide/pages/index.adoc"),
        "= Guide\n\
         \n\
         include::partial$absent.adoc[opts=optional]\n\
         \n\
         include::partial$missing.adoc[]\n",
    );

    let mut catalog = ContentCatalog::new();
    catalog.scan_source(&root).unwrap();
    let site = Pipeline::new(catalog, Vec::new()).render_site().unwrap();
    let page = site
        .pages
        .iter()
        .find(|p| p.url == "demo/guide/index.html")
        .expect("guide index rendered");

    // An absent optional include is what the author asked for; an absent
    // required one is a problem.
    assert_eq!(page.warnings.len(), 1, "{:?}", page.warnings);
    assert!(
        page.warnings[0].contains("missing.adoc"),
        "{:?}",
        page.warnings
    );

    let source = page.block_sources[0].as_ref().expect("block source");
    assert!(
        source.0.ends_with("modules/guide/pages/index.adoc"),
        "{source:?}"
    );
    assert_eq!(source.1, 5);

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn projects_coverage_onto_rendered_blocks() {
    let root = fixture_root("coverage");

    // Coverage for the index page: the title line is verified, the xref
    // paragraph (line 4) is normative but uncovered. The included
    // paragraph's lines belong to the partial, not the page.
    let mut coverage = CoverageData::new();
    coverage
        .load_str(
            r#"{ "coverage": {
                "docs/modules/ROOT/pages/index.adoc": { "1": 1, "4": 0 }
            } }"#,
        )
        .unwrap();

    let mut catalog = ContentCatalog::new();
    let key = catalog.scan_source(&root).unwrap();
    assert_eq!(key, ("demo".to_string(), None));

    // A second scope with identical keys but a different component must
    // never leak onto this source's pages: were it consulted, every line
    // would read verified.
    let mut foreign = CoverageData::new();
    foreign
        .load_str(
            r#"{ "coverage": {
                "docs/modules/ROOT/pages/index.adoc": { "1": 1, "4": 1 }
            } }"#,
        )
        .unwrap();

    let pipeline = Pipeline::new(catalog, Vec::new()).with_coverage(vec![
        CoverageScope {
            data: Arc::new(foreign),
            prefix: "docs".to_string(),
            components: vec![("other".to_string(), Some("2.0".to_string()))],
        },
        CoverageScope {
            data: Arc::new(coverage),
            prefix: "docs".to_string(),
            components: vec![key],
        },
    ]);
    let site = pipeline.render_site().unwrap();

    let index = site
        .pages
        .iter()
        .find(|p| p.url == "demo/index.html")
        .expect("index page rendered");
    let setup = site
        .pages
        .iter()
        .find(|p| p.url == "demo/guide/setup.html")
        .expect("setup page rendered");

    // The index has two overlay blocks (its own paragraph plus the
    // included one); the xref paragraph is uncovered, the include-origin
    // paragraph carries no coverage of this page's lines (the verified
    // title line belongs to no block).
    let index_coverage = index.coverage.as_ref().expect("index coverage");
    let states: Vec<BlockState> = index_coverage.blocks.iter().map(|b| b.state).collect();
    assert_eq!(
        states,
        vec![BlockState::Uncovered, BlockState::NonNormative]
    );
    assert_eq!(index_coverage.counts.uncovered, 1);
    assert_eq!(index_coverage.counts.non_normative, 1);
    assert_eq!(index_coverage.percent_verified(), 0);

    // Pages without coverage data stay overlay-free.
    assert!(setup.coverage.is_none());

    // Click-to-source targets (PLAN.md §9.3): the index's own paragraph
    // points into index.adoc at its line, while the included paragraph
    // resolves through the catalog to the partial it came from.
    assert_eq!(index.block_sources.len(), 2);
    let own = index.block_sources[0].as_ref().expect("own block source");
    assert!(own.0.ends_with("modules/ROOT/pages/index.adoc"), "{own:?}");
    assert_eq!(own.1, 4);
    let included = index.block_sources[1].as_ref().expect("included source");
    assert!(
        included.0.ends_with("modules/ROOT/partials/shared.adoc"),
        "{included:?}"
    );
    assert_eq!(included.1, 1);

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn tells_a_page_from_a_partial_with_the_same_name() {
    let root = std::env::temp_dir().join(format!("bokfell-e2e-same-name-{}", std::process::id()));
    write(
        &root.join("antora.yml"),
        "name: demo\ntitle: Demo Docs\nversion: ~\n",
    );
    write(
        &root.join("modules/ROOT/pages/index.adoc"),
        "= Home\n\nFrom the page.\n\ninclude::index.adoc[]\n\nFrom the page again.\n",
    );
    write(
        &root.join("modules/ROOT/partials/index.adoc"),
        "\nFrom the partial.\n",
    );

    let mut catalog = ContentCatalog::new();
    catalog.scan_source(&root).unwrap();
    let mut coverage = CoverageData::new();
    coverage
        .load_str(
            r#"{ "coverage": { "docs/modules/ROOT/pages/index.adoc": { "2": 1, "3": 1, "7": 1 } } }"#,
        )
        .unwrap();
    let pipeline = Pipeline::new(catalog, Vec::new()).with_coverage(vec![CoverageScope {
        data: Arc::new(coverage),
        prefix: "docs".to_string(),
        components: vec![("demo".to_string(), None)],
    }]);
    let site = pipeline.render_site().unwrap();
    let page = &site.pages[0];

    let sources: Vec<(String, usize)> = page
        .block_sources
        .iter()
        .map(|source| {
            let (path, line) = source.as_ref().expect("block source");
            let family = path.parent().unwrap().file_name().unwrap();
            (family.to_str().unwrap().to_string(), *line)
        })
        .collect();
    assert_eq!(
        sources,
        [
            ("pages".to_string(), 3),
            ("partials".to_string(), 2),
            ("pages".to_string(), 7),
        ]
    );

    // Line 2 of the coverage data is the page's, not the partial's.
    let states: Vec<BlockState> = page
        .coverage
        .as_ref()
        .expect("coverage")
        .blocks
        .iter()
        .map(|b| b.state)
        .collect();
    assert_eq!(
        states,
        [
            BlockState::Verified,
            BlockState::NonNormative,
            BlockState::Verified,
        ]
    );

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn highlights_code_blocks_when_composing_a_page() {
    let root = std::env::temp_dir().join(format!("bokfell-e2e-code-{}", std::process::id()));
    write(
        &root.join("antora.yml"),
        "name: demo\ntitle: Demo Docs\nversion: ~\n",
    );
    write(
        &root.join("modules/ROOT/pages/index.adoc"),
        "= Code\n\
         \n\
         [source,rust]\n\
         ----\n\
         let x = 1; // <1>\n\
         let y: Vec<u8>;\n\
         ----\n\
         <1> A number.\n\
         \n\
         [source,sh,subs=+quotes]\n\
         ----\n\
         cargo install *bokfell*\n\
         ----\n\
         \n\
         [source,no-such-language]\n\
         ----\n\
         let z = 1;\n\
         ----\n",
    );

    let compose = |attributes: Vec<(String, Option<String>)>| {
        let mut catalog = ContentCatalog::new();
        catalog.scan_source(&root).unwrap();
        let site = Pipeline::new(catalog, attributes).render_site().unwrap();
        let page = &site.pages[0];
        assert!(page.warnings.is_empty(), "{:?}", page.warnings);
        Theme::default_theme()
            .unwrap()
            .compose_page(&PageContext {
                site_title: "Demo",
                url: &page.url,
                title_html: page.title_html.as_deref(),
                title_text: page.title_text.as_deref(),
                description: None,
                edit_url: None,
                site_url: None,
                canonical_url: None,
                root_path: None,
                contents: &page.contents,
                nav: &site.navs[0].1,
                home_url: "index.html",
                page_nav: PageNav::default(),
                versions: &[],
                coverage: None,
                diff: None,
                overlay_json: None,
            })
            .unwrap()
    };

    let html = compose(Vec::new());
    assert!(
        html.contains("<span class=\"storage type\">let</span> x"),
        "{html}"
    );

    // The callout number survives, outside the comment that hides it.
    assert!(
        html.contains("// </span><b class=\"conum\">(1)</b>\n"),
        "{html}"
    );
    assert!(
        html.contains("Vec&lt;<span class=\"storage type\">u8</span>&gt;"),
        "{html}"
    );

    // So does the markup of an extra substitution.
    assert!(
        html.contains(
            "<span class=\"variable function\">cargo</span> install <strong>bokfell</strong>"
        ),
        "{html}"
    );
    assert!(html.contains(">let z = 1;</code>"), "{html}");

    // Blocks marked for a client-side highlighter are left to it.
    let html = compose(vec![(
        "source-highlighter".to_string(),
        Some("highlight.js".to_string()),
    )]);
    assert!(
        html.contains("<pre class=\"highlightjs highlight\">"),
        "{html}"
    );
    assert!(html.contains(">let x = 1; // <b"), "{html}");

    std::fs::remove_dir_all(&root).unwrap();
}
