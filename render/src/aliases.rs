//! Page aliases: URLs that redirect to a page, and references that resolve
//! to it. A page claims aliases with its `page-aliases` attribute, and a
//! component version's start page claims its index URL when no page has it.

use asciidoc_parser::document::Document;
use bokfell_model::{ContentCatalog, Coords, Family, ResourceRef};

use crate::{
    resolver::{plain_attribute, SiteIndex},
    RenderError,
};

/// A URL that leads to a page published elsewhere.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PageAlias {
    /// The coordinates the alias answers to. No file has them.
    pub coords: Coords,
    /// The alias's site-root-relative URL.
    pub url: String,
    /// The page it leads to.
    pub target: Coords,
}

/// Registers the index of each component version whose start page is some
/// other page. Returns a warning for each start page that doesn't exist.
pub(crate) fn register_start_pages(
    catalog: &ContentCatalog,
    index: &mut SiteIndex,
) -> Result<Vec<String>, RenderError> {
    let mut warnings = Vec::new();
    for component in catalog.components() {
        let Some(spec) = &component.desc.start_page else {
            continue;
        };
        let from = Coords {
            component: component.desc.name.clone(),
            version: component.desc.version.clone(),
            module: "ROOT".to_string(),
            family: Family::Page,
            path: String::new(),
        };
        let start = ResourceRef::parse(spec)
            .map(|reference| catalog.resolve_coords(&reference, &from, Family::Page))
            .filter(|c| {
                c.family == Family::Page
                    && c.component == from.component
                    && c.version == from.version
                    && index.get(c).is_some()
            });
        let Some(start) = start else {
            warnings.push(format!(
                "{}@{}: start page not found: {spec}",
                from.version.as_deref().unwrap_or("~"),
                from.component
            ));
            continue;
        };

        let coords = Coords {
            path: "index.adoc".to_string(),
            ..from
        };
        if catalog.get(&coords).is_none() {
            register(catalog, index, coords, &start)?;
        }
    }
    Ok(warnings)
}

/// Registers the aliases in a page's `page-aliases` attribute. Returns a
/// warning for each entry that cannot be the ID of a published page.
pub(crate) fn register_page_aliases(
    catalog: &ContentCatalog,
    index: &mut SiteIndex,
    page: &Coords,
    document: &Document,
) -> Result<Vec<String>, RenderError> {
    let mut warnings = Vec::new();
    let aliases = plain_attribute(document, "page-aliases").unwrap_or_default();
    for spec in aliases.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let coords = ResourceRef::parse(spec)
            .filter(stays_in_site)
            .map(|r| catalog.resolve_coords(&r, page, Family::Page))
            .map(|mut coords| {
                if !coords.path.ends_with(".adoc") {
                    coords.path.push_str(".adoc");
                }
                coords
            })
            .filter(|c| c.family == Family::Page && ContentCatalog::url_for(c).is_some());
        match coords {
            Some(coords) => register(catalog, index, coords, page)?,
            None => warnings.push(format!("invalid page alias: {spec}")),
        }
    }
    Ok(warnings)
}

/// Whether an alias's ID leads to a file below the site's root, whatever
/// the platform. (Resolving the ID drops any `../` its path starts with.)
fn stays_in_site(alias: &ResourceRef) -> bool {
    let is_segment = |s: &str| !s.contains(['/', '\\']) && !matches!(s, "." | "..");
    let coordinates = [&alias.component, &alias.version, &alias.module];
    coordinates.into_iter().flatten().all(|s| is_segment(s))
        && !alias.path.is_empty()
        && !alias.path.ends_with('/')
        && !alias.path.contains('\\')
}

fn register(
    catalog: &ContentCatalog,
    index: &mut SiteIndex,
    coords: Coords,
    target: &Coords,
) -> Result<(), RenderError> {
    let taken_by = match index.alias(&coords) {
        Some(other) => Some(&other.target),
        None => catalog.get(&coords).map(|file| &file.coords),
    };
    if let Some(taken_by) = taken_by {
        return Err(RenderError::AliasTaken {
            page: target.to_string(),
            taken_by: taken_by.to_string(),
            alias: coords.to_string(),
        });
    }

    let url = ContentCatalog::url_for(&coords).expect("only publishable aliases are registered");
    index.insert_alias(PageAlias {
        coords,
        url,
        target: target.clone(),
    });
    Ok(())
}
