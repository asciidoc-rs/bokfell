//! The sitemap (<https://www.sitemaps.org/protocol.html>), laid out the way
//! Antora does it: `sitemap.xml` lists the pages of a site with one
//! component, or else points to one `sitemap-<component>.xml` per component.

use std::collections::BTreeMap;

use bokfell_model::{ContentCatalog, SiteUrl};
use bokfell_render::{RenderedPage, NOT_FOUND_URL};
use bokfell_theme::escape_html;

/// The site-root-relative URL of the sitemap.
const SITEMAP_URL: &str = "sitemap.xml";

/// The most URLs the protocol allows in one file; a component with more
/// gets several.
const MAX_URLS: usize = 50_000;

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
                        && p.url != NOT_FOUND_URL
                })
                .map(|p| p.url.as_str())
                .collect();
            of_version.sort_unstable();
            urls.extend(of_version.iter().filter_map(|url| site_url.absolute(url)));
        }
    }
    lay_out(site_url, &components, MAX_URLS)
}

/// Spreads each component's page URLs over files of at most `max_urls`.
fn lay_out(
    site_url: &SiteUrl,
    components: &BTreeMap<&str, Vec<String>>,
    max_urls: usize,
) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for (name, urls) in components {
        for (i, urls) in urls.chunks(max_urls).enumerate() {
            let file = match i {
                0 => format!("sitemap-{name}.xml"),
                _ => format!("sitemap-{name}.{}.xml", i + 1),
            };
            files.push((file, document("urlset", "url", urls)));
        }
    }
    match files.as_mut_slice() {
        [] => {}
        [(file, _)] => *file = SITEMAP_URL.to_string(),
        parts => {
            let locations: Vec<String> = parts
                .iter()
                .filter_map(|(file, _)| site_url.absolute(file))
                .collect();
            let index = document("sitemapindex", "sitemap", &locations);
            files.push((SITEMAP_URL.to_string(), index));
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_large_component() {
        let site_url = SiteUrl::parse("https://ex.org").unwrap();
        let urls = |n: usize| (0..n).map(|i| format!("https://ex.org/{i}")).collect();
        let names = |components: &[(&'static str, usize)]| -> Vec<String> {
            let components = components.iter().map(|&(name, n)| (name, urls(n)));
            lay_out(&site_url, &components.collect(), 2)
                .into_iter()
                .map(|(file, _)| file)
                .collect()
        };
        assert_eq!(names(&[("a", 0)]), [""; 0]);
        assert_eq!(names(&[("a", 2), ("b", 0)]), ["sitemap.xml"]);
        assert_eq!(
            names(&[("a", 3), ("b", 1)]),
            [
                "sitemap-a.xml",
                "sitemap-a.2.xml",
                "sitemap-b.xml",
                "sitemap.xml"
            ]
        );
    }
}
