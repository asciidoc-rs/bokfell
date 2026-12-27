//! Catalog-backed `include::` resolution.
//!
//! Antora resolves include targets through its content catalog (resource
//! IDs like `partial$note.adoc`), not the filesystem. The parser's
//! `IncludeFileHandler` trait receives every include target, so this
//! handler serves catalog resources — falling back to a path relative to
//! the including file for targets that are not resource IDs.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use asciidoc_parser::parser::{IncludeContext, IncludeFileHandler, IncludeResolution};
use bokfell_model::{ContentCatalog, Coords, Family, ResourceRef};

/// Resolves `include::` targets through the content catalog.
///
/// The handler is created per parsed file, seeded with that file's
/// coordinates. Nested includes are tracked by remembering, for every
/// target served, which coordinates it resolved to — the parser hands the
/// including file's target string back as `source` for its nested
/// includes.
/// (`served` is a `Mutex`, not a `RefCell`, so the handler is `Send +
/// Sync` — required to travel inside `asciidoc_html5::Options`.)
#[derive(Debug)]
pub struct CatalogIncludeHandler {
    catalog: Arc<ContentCatalog>,
    root: Coords,
    root_dir: Option<PathBuf>,
    served: Mutex<HashMap<String, Coords>>,
}

impl CatalogIncludeHandler {
    /// Creates the handler for a file at `root` coordinates, whose source
    /// lives in `root_dir` (for relative fallback resolution).
    pub fn new(catalog: Arc<ContentCatalog>, root: Coords, root_dir: Option<PathBuf>) -> Self {
        CatalogIncludeHandler {
            catalog,
            root,
            root_dir,
            served: Mutex::new(HashMap::new()),
        }
    }

    /// The coordinates the include context resolves against: the
    /// including file's, when we've served it before; the root file's
    /// otherwise.
    fn coords_for(&self, source: Option<&str>) -> Coords {
        source
            .and_then(|s| self.served.lock().expect("served lock").get(s).cloned())
            .unwrap_or_else(|| self.root.clone())
    }

    fn read(&self, path: &std::path::Path) -> IncludeResolution {
        match std::fs::read(path) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => IncludeResolution::Found(text.into()),
                Err(_) => IncludeResolution::NotDecodable,
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => IncludeResolution::NotFound,
            Err(_) => IncludeResolution::NotReadable,
        }
    }
}

/// Reads an include target as a resource ID. A target that climbs
/// directories without naming any coordinate (`../shared/note.adoc`) is a
/// file path, relative to the including file, rather than an ID.
fn parse_include_target(target: &str) -> Option<ResourceRef> {
    let is_path = !target.contains(['$', ':', '@']) && target.split('/').any(|s| s == "..");
    (!is_path).then(|| ResourceRef::parse(target)).flatten()
}

/// Resolves an include target (as recorded in a document's source map)
/// back to the file it was served from, mirroring
/// [`CatalogIncludeHandler`]'s resolution order: resource IDs through the
/// catalog, then a path relative to the including file's directory.
///
/// Targets of *nested* includes resolve against `from` (the page's own
/// coordinates) rather than the intermediate file's, so a deeply nested
/// origin can come back `None`; callers treat that as "not editable".
pub fn resolve_include_source(
    catalog: &ContentCatalog,
    from: &Coords,
    root_dir: Option<&Path>,
    target: &str,
) -> Option<PathBuf> {
    if let Some(reference) = parse_include_target(target) {
        let default_family = if reference.family.is_some() {
            Family::Partial
        } else if from.family == Family::Partial || from.family == Family::Example {
            from.family
        } else {
            Family::Partial
        };
        if let Some(file) = catalog.resolve(&reference, from, default_family) {
            return Some(file.src_path.clone());
        }
    }

    root_dir
        .map(|dir| dir.join(target))
        .filter(|path| path.is_file())
}

impl IncludeFileHandler for CatalogIncludeHandler {
    fn resolve_target(&self, context: &IncludeContext<'_>) -> IncludeResolution {
        let target = context.target();

        // A partial can have the same file name as the page that includes it.
        let source = context.source().filter(|_| context.source_is_included());
        let from = self.coords_for(source);

        // Resource-ID resolution first. Includes default to the partial
        // family; an explicit family coordinate (`example$`, `page$`) wins.
        if let Some(reference) = parse_include_target(target) {
            let default_family = if reference.family.is_some() {
                // Explicit family; the default is unused.
                Family::Partial
            } else if from.family == Family::Partial || from.family == Family::Example {
                // A partial including a sibling by bare path stays in its
                // own family.
                from.family
            } else {
                Family::Partial
            };

            if let Some(file) = self.catalog.resolve(&reference, &from, default_family) {
                let resolution = self.read(&file.src_path);
                if matches!(resolution, IncludeResolution::Found(_)) {
                    self.served
                        .lock()
                        .expect("served lock")
                        .insert(target.to_string(), file.coords.clone());
                }
                return resolution;
            }
        }

        // Fallback: a plain path relative to the root file's directory
        // (covers non-catalog layouts and nav files including fragments).
        if let Some(dir) = &self.root_dir {
            let candidate = dir.join(target);
            if candidate.is_file() {
                return self.read(&candidate);
            }
        }

        IncludeResolution::NotFound
    }
}
