//! Catalog-backed image targets.
//!
//! Antora reads an image target as a resource ID of the image family, so
//! `image::api:pic.png[]` shows an image of the `api` module, and
//! `imagesdir` plays no part.

use std::sync::Arc;

use asciidoc_html5::ImageTargetResolver;
use bokfell_model::{relative_url, ContentCatalog, Coords, Family, ResourceRef, VirtualFile};

/// Maps the image targets of one page to URLs through the content catalog.
#[derive(Debug)]
pub(crate) struct CatalogImageResolver {
    pub(crate) catalog: Arc<ContentCatalog>,

    /// The page that shows the images.
    pub(crate) from: Coords,
    pub(crate) page_url: String,

    /// The path to link from, when given, rather than relative to the page.
    pub(crate) link_root: Option<String>,
}

impl ImageTargetResolver for CatalogImageResolver {
    fn resolve_image_target(&self, target: &str) -> Option<String> {
        if is_url(target) {
            return None;
        }

        // Like Antora, leave a target that the catalog does not hold as
        // written.
        let url = published_image(&self.catalog, target, &self.from)
            .and_then(|file| file.url.as_deref())
            .map(|url| match &self.link_root {
                Some(root) => format!("{root}{url}"),
                None => relative_url(&self.page_url, url),
            });
        Some(url.unwrap_or_else(|| target.to_string()))
    }

    /// The usual text, from the file name, without the coordinates before it.
    fn default_alt(&self, target: &str) -> Option<String> {
        if is_url(target) {
            return None;
        }

        let name = target.rsplit('/').next()?;
        let (_, name) = name.rsplit_once(':')?;
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        Some(stem.replace(['-', '_'], " "))
    }
}

/// Whether an image target is a URL rather than a resource ID.
pub(crate) fn is_url(target: &str) -> bool {
    target.contains("://") || target.starts_with("data:")
}

/// The published file that an image target names on the page at `from`.
pub(crate) fn published_image<'a>(
    catalog: &'a ContentCatalog,
    target: &str,
    from: &Coords,
) -> Option<&'a VirtualFile> {
    let reference = ResourceRef::parse(target)?;
    catalog
        .resolve(&reference, from, Family::Image)
        .filter(|file| file.url.is_some())
}
