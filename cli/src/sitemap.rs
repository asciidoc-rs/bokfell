//! The sitemap (<https://www.sitemaps.org/protocol.html>), laid out the way
//! Antora does it: `sitemap.xml` lists the pages of a site with one
//! component, or else points to one `sitemap-<component>.xml` per component.

use std::collections::BTreeMap;

use bokfell_model::{ContentCatalog, SiteUrl};
use bokfell_render::RenderedPage;
use bokfell_theme::escape_html;

/// Builds the site's sitemap files as `(site-root-relative URL, bytes)`:
/// none when `site_url` is not absolute.
///
/// Within a component, pages are ordered newest version first, then by URL.
/// Unlike Antora, entries have no `lastmod`: Antora states the build time,
/// which says nothing about when a page changed.
pub fn files(
    site_url: &SiteUrl,
    catalog: &ContentCatalog,
    pages: &[RenderedPage],
) -> Vec<(String, Vec<u8>)> {
    let mut components: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for component in catalog.components() {
        components.entry(&component.desc.name).or_default();
    }
    for (name, urls) in &mut components {
        for version in catalog.versions_of(name) {
            let mut of_version: Vec<&str> = pages
                .iter()
                .filter(|p| {
                    p.coords.component == *name
                        && p.coords.version == version.desc.version
                        && p.url != crate::NOT_FOUND_URL
                })
                .map(|p| p.url.as_str())
                .collect();
            of_version.sort_unstable();
            urls.extend(of_version.iter().filter_map(|url| site_url.absolute(url)));
        }
    }
    components.retain(|_, urls| !urls.is_empty());

    if components.len() < 2 {
        return components
            .values()
            .map(|urls| ("sitemap.xml".to_string(), document("urlset", "url", urls)))
            .collect();
    }

    let mut files = Vec::new();
    let mut parts = Vec::new();
    for (name, urls) in &components {
        let file = format!("sitemap-{name}.xml");
        parts.extend(site_url.absolute(&file));
        files.push((file, document("urlset", "url", urls)));
    }
    files.push((
        "sitemap.xml".to_string(),
        document("sitemapindex", "sitemap", &parts),
    ));
    files
}

fn document(root: &str, entry: &str, locations: &[String]) -> Vec<u8> {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <{root} xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n"
    );
    for location in locations {
        out.push_str(&format!(
            "<{entry}>\n<loc>{}</loc>\n</{entry}>\n",
            escape_html(location)
        ));
    }
    out.push_str(&format!("</{root}>\n"));
    out.into_bytes()
}
