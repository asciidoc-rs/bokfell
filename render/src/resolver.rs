//! Site-wide cross-reference resolution.
//!
//! The parser resolves a single document's references against its own
//! catalog; this module supplies the multi-document half: a snapshot index
//! of every page's referenceable elements, and a [`ReferenceResolver`] that
//! resolves in-page targets like the parser's own `CatalogResolver` and
//! path-bearing targets (`page.adoc#frag`, `module:page.adoc`, …) through
//! the content catalog to relative URLs.

use std::{cell::RefCell, collections::HashMap};

use asciidoc_parser::{
    document::{Document, InterpretedValue, RefEntry},
    parser::{ReferenceResolver, ResolutionContext, ResolvedReference},
};
use bokfell_model::{relative_url, ContentCatalog, Coords, Family, ResourceRef, VirtualFile};

use crate::aliases::PageAlias;

/// What the site knows about one rendered page, snapshotted after its
/// deferred parse (the document itself is mutably borrowed during
/// resolution, so resolvers work from these owned copies).
#[derive(Debug, Default)]
pub struct PageInfo {
    /// Site-root-relative URL.
    pub url: String,
    /// The page's title as plain text, not HTML-escaped (for `<title>` and
    /// nav labels).
    pub title_text: Option<String>,
    /// The page's title as rendered inline HTML (also the default xref
    /// text).
    pub title_html: Option<String>,
    /// The page's navigation label: its `navtitle` attribute when set,
    /// else the plain title (Antora's rule for empty xref text in nav).
    pub nav_text: Option<String>,
    /// Referenceable elements by id.
    pub refs: HashMap<String, RefEntry>,
    /// Reference-text → id (for natural cross-references).
    pub reftext_to_id: HashMap<String, String>,
}

impl PageInfo {
    /// Snapshots a parsed page.
    pub fn from_document(url: String, document: &Document) -> Self {
        let mut refs = HashMap::new();
        let mut reftext_to_id = HashMap::new();
        for (id, entry) in document.catalog().entries() {
            if let Some(reftext) = &entry.reftext {
                reftext_to_id
                    .entry(reftext.clone())
                    .or_insert_with(|| id.to_string());
            }
            refs.insert(id.to_string(), entry.clone());
        }

        let title_text = document
            .doctitle_sanitized()
            .map(|title| bokfell_search::decode_entities(&title));
        let nav_text = plain_attribute(document, "navtitle").or_else(|| title_text.clone());

        PageInfo {
            url,
            title_text,
            title_html: document.doctitle().map(str::to_string),
            nav_text,
            refs,
            reftext_to_id,
        }
    }
}

/// The value of a document attribute as plain text, not HTML-escaped.
pub(crate) fn plain_attribute(document: &Document, name: &str) -> Option<String> {
    match &*document.attribute_value(name) {
        InterpretedValue::Value(v) => Some(bokfell_search::decode_entities(v)),
        _ => None,
    }
}

/// Like [`plain_attribute`], but an attribute that is set without a value
/// is an empty string.
pub(crate) fn set_attribute(document: &Document, name: &str) -> Option<String> {
    match &*document.attribute_value(name) {
        InterpretedValue::Set => Some(String::new()),
        _ => plain_attribute(document, name),
    }
}

/// The site-wide reference index: one [`PageInfo`] per page, keyed by
/// coordinates.
#[derive(Debug, Default)]
pub struct SiteIndex {
    pages: HashMap<Coords, PageInfo>,
    aliases: Vec<PageAlias>,
    alias_index: HashMap<Coords, usize>,
}

impl SiteIndex {
    /// Creates an empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a page's snapshot.
    pub fn insert(&mut self, coords: Coords, info: PageInfo) {
        self.pages.insert(coords, info);
    }

    /// Looks up a page snapshot.
    pub fn get(&self, coords: &Coords) -> Option<&PageInfo> {
        self.pages.get(coords)
    }

    pub(crate) fn insert_alias(&mut self, alias: PageAlias) {
        self.alias_index
            .insert(alias.coords.clone(), self.aliases.len());
        self.aliases.push(alias);
    }

    pub(crate) fn alias(&self, coords: &Coords) -> Option<&PageAlias> {
        self.alias_index.get(coords).map(|&i| &self.aliases[i])
    }

    pub(crate) fn into_aliases(self) -> Vec<PageAlias> {
        self.aliases
    }

    /// Resolves a reference to a cataloged file, through a page alias if
    /// need be.
    pub(crate) fn resolve<'a>(
        &self,
        catalog: &'a ContentCatalog,
        reference: &ResourceRef,
        from: &Coords,
    ) -> Option<&'a VirtualFile> {
        let coords = catalog.resolve_coords(reference, from, Family::Page);
        catalog.get(self.alias(&coords).map_or(&coords, |alias| &alias.target))
    }
}

/// The per-page [`ReferenceResolver`]: own-page targets resolve to `#id`
/// fragments (by id, then by reference text, mirroring the parser's
/// `CatalogResolver`); path-bearing targets resolve through the catalog to
/// a URL relative to this page.
pub struct PageResolver<'a> {
    catalog: &'a ContentCatalog,
    site: &'a SiteIndex,
    from: Coords,
    own: &'a PageInfo,
    link_root: Option<&'a str>,
    unresolved: RefCell<Vec<String>>,
}

impl<'a> PageResolver<'a> {
    /// Builds the resolver for the page at `from`.
    pub fn new(
        catalog: &'a ContentCatalog,
        site: &'a SiteIndex,
        from: Coords,
        own: &'a PageInfo,
    ) -> Self {
        PageResolver {
            catalog,
            site,
            from,
            own,
            link_root: None,
            unresolved: RefCell::new(Vec::new()),
        }
    }

    /// Links to other pages from this path, when given, rather than relative
    /// to the page.
    pub(crate) fn with_link_root(mut self, link_root: Option<&'a str>) -> Self {
        self.link_root = link_root;
        self
    }

    /// The path-bearing targets the catalog could not resolve, each once, in
    /// the order they were met. The parser reports only unresolved in-page
    /// targets: it takes a path-bearing one to have the destination it
    /// derived from the path.
    pub fn into_unresolved(self) -> Vec<String> {
        self.unresolved.into_inner()
    }

    /// Records a target that names a document the catalog does not hold.
    fn report_unresolved(&self, target: &str) {
        // `#` and `#id` name this page, not another document.
        if target.starts_with('#') {
            return;
        }
        let mut unresolved = self.unresolved.borrow_mut();
        if !unresolved.iter().any(|t| t == target) {
            unresolved.push(target.to_string());
        }
    }

    fn resolve_path_target(&self, target: &str) -> Option<ResolvedReference> {
        let (path_part, fragment) = match target.split_once('#') {
            Some((p, f)) => (p, Some(f)),
            None => (target, None),
        };

        let reference = ResourceRef::parse(path_part)?;
        let file = self.site.resolve(self.catalog, &reference, &self.from)?;
        let target_url = file.url.as_deref()?;
        let target_info = self.site.get(&file.coords);

        let mut href = match self.link_root {
            Some(root) => format!("{root}{target_url}"),
            None => relative_url(&self.own.url, target_url),
        };
        if let Some(f) = fragment {
            href.push('#');
            href.push_str(f);

            // Prefer the fragment target's own reference text.
            if let Some(entry) = target_info.and_then(|info| info.refs.get(f)) {
                return Some(ResolvedReference::from_entry(href, entry));
            }
        }

        // A target without a title (an attachment, say) is named by its
        // resource ID.
        let text = target_info
            .and_then(|info| info.title_html.clone())
            .unwrap_or_else(|| target.to_string());
        Some(ResolvedReference::new(href, Some(text)))
    }
}

impl ReferenceResolver for PageResolver<'_> {
    fn resolve(&self, context: &ResolutionContext<'_>) -> Option<ResolvedReference> {
        // A target the parser derived a document destination for is a
        // path-bearing reference — ours to resolve through the catalog. A
        // catalog miss returns `None`, falling back to the parser's derived
        // destination, and is ours to report.
        if context.derived.is_some() {
            let resolved = self.resolve_path_target(context.target);
            if resolved.is_none() {
                self.report_unresolved(context.target);
            }
            return resolved;
        }

        // Otherwise mirror the parser's own single-document resolution
        // against this page's snapshot: direct id match first…
        if let Some(entry) = self.own.refs.get(context.target) {
            return Some(ResolvedReference::from_entry(
                format!("#{}", context.target),
                entry,
            ));
        }

        // …then a natural cross-reference by reference text.
        if let Some(id) = self.own.reftext_to_id.get(context.target) {
            return self
                .own
                .refs
                .get(id)
                .map(|entry| ResolvedReference::from_entry(format!("#{id}"), entry));
        }

        None
    }
}
