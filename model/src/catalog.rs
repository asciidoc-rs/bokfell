//! The content catalog: every file of every component version, addressable
//! by coordinates, with computed output paths and site URLs.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use crate::{
    descriptor::{ComponentDescriptor, DescriptorError},
    origin::{EditUrl, Origin},
    resource::{Family, ResourceRef},
};

/// Errors from scanning content sources into the catalog.
#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    /// The source root has no `antora.yml`.
    #[error("content source {0} has no antora.yml")]
    MissingDescriptor(PathBuf),

    /// The descriptor failed to load.
    #[error(transparent)]
    Descriptor(#[from] DescriptorError),

    /// A directory walk failed.
    #[error("cannot read {path}: {source}")]
    Io {
        /// The path being read.
        path: String,
        /// The underlying I/O error.
        source: std::io::Error,
    },

    /// Two files claimed the same resource coordinates.
    #[error("duplicate resource {0}")]
    DuplicateResource(String),
}

/// The full coordinates of one cataloged file.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct Coords {
    /// Component name.
    pub component: String,
    /// Component version (`None` = versionless).
    pub version: Option<String>,
    /// Module name (`ROOT` for the root module).
    pub module: String,
    /// Resource family.
    pub family: Family,
    /// Family-relative source path, `/`-separated, with its source
    /// extension (e.g. `tables/borders.adoc`).
    pub path: String,
}

impl std::fmt::Display for Coords {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}@{}:{}:{}${}",
            self.version.as_deref().unwrap_or("~"),
            self.component,
            self.module,
            self.family,
            self.path
        )
    }
}

/// One cataloged file.
#[derive(Clone, Debug)]
pub struct VirtualFile {
    /// The file's coordinates.
    pub coords: Coords,
    /// Absolute filesystem path of the source.
    pub src_path: PathBuf,
    /// Site-root-relative output path/URL (no leading slash), for
    /// publishable families; `None` for partials, examples, nav files, and
    /// private files (any path segment starting with `_`), which stay
    /// addressable by `include::` but are never published.
    pub url: Option<String>,
    /// The git origin of the content root the file is from, when known.
    pub origin: Option<Arc<Origin>>,
    /// The web page to edit the source file on, when known.
    pub edit_url: Option<String>,
}

/// A content source root: a directory holding an `antora.yml`.
#[derive(Clone, Debug, Default)]
pub struct ContentRoot {
    /// The directory.
    pub path: PathBuf,
    /// The component version, when it doesn't come from `antora.yml` (but
    /// from the git ref the source was aggregated from, say).
    pub version_override: Option<String>,
    /// The git origin of the files, when known.
    pub origin: Option<Arc<Origin>>,
    /// How the pages link to their source files.
    pub edit_url: EditUrl,
}

/// One component version registered in the catalog.
///
/// A component version may be *distributed*: assembled from several content
/// source roots whose descriptors name the same component and version.
#[derive(Clone, Debug)]
pub struct Component {
    /// The parsed descriptor. For a distributed component version, each
    /// later source's keys override the earlier ones'.
    pub desc: ComponentDescriptor,
    /// The content source roots, in scan order.
    pub roots: Vec<ContentRoot>,
}

impl Component {
    /// Site-wide attribute seeds contributed by this component's
    /// descriptor: `(name, Some(value))` to set, `(name, None)` to unset.
    pub fn attribute_seeds(&self) -> Vec<(String, Option<String>)> {
        self.desc.asciidoc.attribute_seeds()
    }

    /// The label this version is shown under: the explicit
    /// `display_version`, else the version with any prerelease identifier
    /// appended (`2.0 Beta`, `2.0-rc.1`), else `default`.
    pub fn display_version(&self) -> String {
        if let Some(label) = &self.desc.display_version {
            return label.clone();
        }
        let prerelease = match &self.desc.prerelease {
            Some(serde_norway::Value::String(s)) if !s.is_empty() => Some(s.as_str()),
            _ => None,
        };
        match (self.desc.version.as_deref(), prerelease) {
            (Some(version), Some(pre)) if pre.starts_with(['-', '.']) => {
                format!("{version}{pre}")
            }
            (Some(version), Some(pre)) => format!("{version} {pre}"),
            (Some(version), None) => version.to_string(),
            (None, Some(pre)) => pre.to_string(),
            (None, None) => "default".to_string(),
        }
    }

    /// Whether this component version is marked prerelease (`prerelease:`
    /// set to anything but `false`/`null` in `antora.yml`).
    pub fn is_prerelease(&self) -> bool {
        !matches!(
            &self.desc.prerelease,
            None | Some(serde_norway::Value::Null) | Some(serde_norway::Value::Bool(false))
        )
    }
}

/// The content catalog.
#[derive(Debug, Default)]
pub struct ContentCatalog {
    components: Vec<Component>,
    files: Vec<VirtualFile>,
    index: HashMap<Coords, usize>,
}

impl ContentCatalog {
    /// Creates an empty catalog.
    pub fn new() -> Self {
        Self::default()
    }

    /// Scans one content source root (a directory containing `antora.yml`
    /// and `modules/`) into the catalog, returning the scanned component's
    /// `(name, version)` key. Scanning a second root of the same component
    /// version adds to it (Antora's distributed component versions).
    pub fn scan_source(&mut self, root: &Path) -> Result<(String, Option<String>), CatalogError> {
        self.scan_root(ContentRoot {
            path: root.to_path_buf(),
            ..Default::default()
        })
    }

    /// Like [`scan_source`](Self::scan_source), with the component version
    /// overridden.
    pub fn scan_source_versioned(
        &mut self,
        root: &Path,
        version_override: Option<&str>,
    ) -> Result<(String, Option<String>), CatalogError> {
        self.scan_root(ContentRoot {
            path: root.to_path_buf(),
            version_override: version_override.map(str::to_string),
            ..Default::default()
        })
    }

    /// Like [`scan_source`](Self::scan_source), with all that is known about
    /// the root.
    pub fn scan_root(
        &mut self,
        root: ContentRoot,
    ) -> Result<(String, Option<String>), CatalogError> {
        let descriptor_path = root.path.join("antora.yml");
        if !descriptor_path.is_file() {
            return Err(CatalogError::MissingDescriptor(root.path));
        }
        let mut desc = ComponentDescriptor::load(&descriptor_path)?;
        if let Some(version) = &root.version_override {
            desc.version = Some(version.clone());
        }

        // One spelling per file, so that nav entries compare with each other
        // and with the paths a scan finds.
        for path in &mut desc.nav {
            *path = normalize_path(path);
        }

        // The scanned component's key, so callers can associate
        // per-source data (e.g. spec coverage) with exactly the component
        // version this scan contributed.
        let key = (desc.name.clone(), desc.version.clone());

        let existing = self
            .components
            .iter()
            .position(|c| c.desc.name == key.0 && c.desc.version == key.1);
        let position = match existing {
            Some(position) => {
                // Another source of a distributed component version. Its
                // descriptor can change which files are navigation, so the
                // whole component version is cataloged afresh.
                let component = &mut self.components[position];
                component.desc.override_with(desc);
                component.roots.push(root);
                self.remove_files_of(&key.0, key.1.as_deref());
                position
            }
            None => {
                self.components.push(Component {
                    desc,
                    roots: vec![root],
                });
                self.components.len() - 1
            }
        };

        let component = self.components[position].clone();
        for root in &component.roots {
            self.scan_modules(&component, root)?;
        }
        self.register_nav_files(&component)?;
        Ok(key)
    }

    fn remove_files_of(&mut self, name: &str, version: Option<&str>) {
        self.files
            .retain(|f| f.coords.component != name || f.coords.version.as_deref() != version);
        self.index = self
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.coords.clone(), i))
            .collect();
    }

    fn scan_modules(
        &mut self,
        component: &Component,
        root: &ContentRoot,
    ) -> Result<(), CatalogError> {
        let modules_dir = root.path.join("modules");
        for module_entry in read_dir_sorted(&modules_dir)? {
            if !module_entry.is_dir() {
                continue;
            }
            let module = file_name_string(&module_entry);
            if module.starts_with('.') {
                continue;
            }

            for family in [
                Family::Page,
                Family::Partial,
                Family::Image,
                Family::Attachment,
                Family::Example,
            ] {
                let family_dir = module_entry.join(family.dir_name().expect("family has dir"));
                if !family_dir.is_dir() {
                    continue;
                }
                self.scan_family(component, root, &module, family, &family_dir)?;
            }
        }
        Ok(())
    }

    fn scan_family(
        &mut self,
        component: &Component,
        root: &ContentRoot,
        module: &str,
        family: Family,
        family_dir: &Path,
    ) -> Result<(), CatalogError> {
        for path in walk_files(family_dir)? {
            let rel = path
                .strip_prefix(family_dir)
                .expect("walked file is under its family dir");
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");

            // Antora's rules: dotfiles and editor backups are hidden from
            // the catalog, only `.adoc` files are pages, and an image needs
            // a file extension.
            let base = rel.rsplit('/').next().unwrap_or(&rel);
            if base.starts_with('.') || base.ends_with('~') {
                continue;
            }
            if family == Family::Page && !base.ends_with(".adoc") {
                continue;
            }
            if family == Family::Image && !base.contains('.') {
                continue;
            }

            // A registered navigation file is only that, even when it is
            // stored in a family directory.
            let dir = family.dir_name().expect("family has dir");
            let source_path = format!("modules/{module}/{dir}/{rel}");
            if component.desc.nav.contains(&source_path) {
                continue;
            }

            let coords = Coords {
                component: component.desc.name.clone(),
                version: component.desc.version.clone(),
                module: module.to_string(),
                family,
                path: rel,
            };
            self.insert(coords, path, root, &source_path)?;
        }
        Ok(())
    }

    fn register_nav_files(&mut self, component: &Component) -> Result<(), CatalogError> {
        for (i, nav_rel) in component.desc.nav.iter().enumerate() {
            if component.desc.nav[..i].contains(nav_rel) {
                continue;
            }

            // Any root of a distributed component version may hold the
            // file, but only one of them. A missing file is registered all
            // the same, so that reading it reports the problem.
            let mut found = component
                .roots
                .iter()
                .map(|root| (root, root.path.join(nav_rel)))
                .filter(|(_, path)| path.is_file());
            let (root, src) = found.next().unwrap_or_else(|| {
                let root = &component.roots[0];
                (root, root.path.join(nav_rel))
            });
            let conflict = found.next().is_some();

            // Derive the nav file's module from its standard location
            // (`modules/<module>/nav.adoc`); fall back to ROOT.
            let module = Path::new(nav_rel)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>();
            let module = match module.as_slice() {
                [m0, m1, ..] if m0 == "modules" => m1.clone(),
                _ => "ROOT".to_string(),
            };

            let coords = Coords {
                component: component.desc.name.clone(),
                version: component.desc.version.clone(),
                module,
                family: Family::Nav,
                path: nav_rel.clone(),
            };
            if conflict {
                return Err(CatalogError::DuplicateResource(coords.to_string()));
            }
            self.insert(coords, src, root, nav_rel)?;
        }
        Ok(())
    }

    /// `path_in_root` is the file's `/`-separated path within `root`.
    fn insert(
        &mut self,
        coords: Coords,
        src_path: PathBuf,
        root: &ContentRoot,
        path_in_root: &str,
    ) -> Result<(), CatalogError> {
        if self.index.contains_key(&coords) {
            return Err(CatalogError::DuplicateResource(coords.to_string()));
        }

        let url = Self::url_for(&coords);
        let file = VirtualFile {
            coords: coords.clone(),
            src_path,
            url,
            origin: root.origin.clone(),
            edit_url: root.edit_url.for_file(root.origin.as_deref(), path_in_root),
        };
        self.index.insert(coords, self.files.len());
        self.files.push(file);
        Ok(())
    }

    /// Computes the site-root-relative URL for publishable coordinates,
    /// per Antora's rules: `component/version/module/…`, dropping the
    /// component segment for `ROOT`, the version segment when versionless,
    /// and the module segment for `ROOT`; images and attachments gain a
    /// `_images/` / `_attachments/` family segment. Private files (a path
    /// segment starting with `_`) have none.
    fn url_for(coords: &Coords) -> Option<String> {
        let private = coords.path.split('/').any(|s| s.starts_with('_'));
        if private || !coords.family.is_publishable() {
            return None;
        }

        let mut segments: Vec<String> = Vec::new();
        if coords.component != "ROOT" {
            segments.push(coords.component.clone());
        }
        if let Some(v) = &coords.version {
            segments.push(v.clone());
        }
        if coords.module != "ROOT" {
            segments.push(coords.module.clone());
        }

        match coords.family {
            Family::Page => {
                let html = coords
                    .path
                    .strip_suffix(".adoc")
                    .map(|stem| format!("{stem}.html"))
                    .unwrap_or_else(|| coords.path.clone());
                segments.push(html);
            }
            Family::Image => {
                segments.push("_images".to_string());
                segments.push(coords.path.clone());
            }
            Family::Attachment => {
                segments.push("_attachments".to_string());
                segments.push(coords.path.clone());
            }
            _ => unreachable!("non-publishable families returned above"),
        }

        Some(segments.join("/"))
    }

    /// The registered component versions, in scan order.
    pub fn components(&self) -> &[Component] {
        &self.components
    }

    /// The versions of one component, highest (per the display order) first.
    pub fn versions_of(&self, name: &str) -> Vec<&Component> {
        let mut versions: Vec<&Component> = self
            .components
            .iter()
            .filter(|c| c.desc.name == name)
            .collect();
        versions.sort_by(|a, b| {
            crate::versions::version_order(a.desc.version.as_deref(), b.desc.version.as_deref())
        });
        versions
    }

    /// The latest version of a component: the first non-prerelease in
    /// display order, else the first prerelease.
    pub fn latest_of(&self, name: &str) -> Option<&Component> {
        let versions = self.versions_of(name);
        versions
            .iter()
            .find(|c| !c.is_prerelease())
            .or_else(|| versions.first())
            .copied()
    }

    /// The page a component version starts at: its `start_page`, else the
    /// `ROOT` module's index page. `None` when it has neither.
    pub fn start_page_of(&self, component: &Component) -> Option<&VirtualFile> {
        let from = Coords {
            component: component.desc.name.clone(),
            version: component.desc.version.clone(),
            module: "ROOT".to_string(),
            family: Family::Page,
            path: String::new(),
        };
        [component.desc.start_page(), "index.adoc"]
            .into_iter()
            .filter_map(ResourceRef::parse)
            .filter_map(|reference| self.resolve(&reference, &from, Family::Page))
            .find(|file| {
                file.url.is_some()
                    && file.coords.family == Family::Page
                    && file.coords.component == from.component
                    && file.coords.version == from.version
            })
    }

    /// Every version of the page (or other resource) at `coords`: each of
    /// the component's versions, highest first, paired with that version's
    /// matching file when it exists.
    pub fn versions_of_resource(&self, coords: &Coords) -> Vec<(&Component, Option<&VirtualFile>)> {
        self.versions_of(&coords.component)
            .into_iter()
            .map(|component| {
                let candidate = Coords {
                    version: component.desc.version.clone(),
                    ..coords.clone()
                };
                (component, self.get(&candidate))
            })
            .collect()
    }

    /// The site-root-relative URL search engines should index for the page
    /// at `coords`: that of the newest version of the page that is not a
    /// prerelease (Antora's rule). `None` when there is no such version.
    pub fn canonical_url(&self, coords: &Coords) -> Option<&str> {
        self.versions_of_resource(coords)
            .into_iter()
            .filter(|(component, _)| !component.is_prerelease())
            .find_map(|(_, file)| file?.url.as_deref())
    }

    /// All cataloged files.
    pub fn files(&self) -> &[VirtualFile] {
        &self.files
    }

    /// All files of one family.
    pub fn files_of(&self, family: Family) -> impl Iterator<Item = &VirtualFile> {
        self.files.iter().filter(move |f| f.coords.family == family)
    }

    /// Looks a file up by exact coordinates.
    pub fn get(&self, coords: &Coords) -> Option<&VirtualFile> {
        self.index.get(coords).map(|&i| &self.files[i])
    }

    /// Resolves a resource reference against the catalog, defaulting the
    /// omitted coordinates from `from` (the referencing file) and the
    /// family from `default_family`.
    ///
    /// A path starting with `./` resolves relative to the referencing
    /// file's directory within its family; any other path is relative to the
    /// family root. `.` and `..` segments are then collapsed, never climbing
    /// above the family root (Antora's rule).
    pub fn resolve(
        &self,
        reference: &ResourceRef,
        from: &Coords,
        default_family: Family,
    ) -> Option<&VirtualFile> {
        let family = reference.family.unwrap_or(default_family);

        let component = reference
            .component
            .clone()
            .unwrap_or_else(|| from.component.clone());

        // With an explicit component but no explicit version, Antora
        // resolves to that component's *latest* version — including when
        // the reference names the referencing page's own component.
        // Without a component coordinate the reference stays within the
        // referencing version.
        let version = if let Some(v) = &reference.version {
            // `_` is the resource-ID spelling of "versionless".
            (v != "_").then(|| v.clone())
        } else if reference.component.is_some() {
            self.latest_of(&component)?.desc.version.clone()
        } else {
            from.version.clone()
        };

        let module = reference
            .module
            .clone()
            .unwrap_or_else(|| from.module.clone());

        let base = match from.path.rsplit_once('/') {
            Some((dir, _)) if reference.path.starts_with("./") => dir,
            _ => "",
        };
        let path = normalize_path(&format!("{base}/{}", reference.path));
        let path = path.trim_start_matches("../").to_string();

        self.get(&Coords {
            component,
            version,
            module,
            family,
            path,
        })
    }
}

/// Drops empty and `.` segments of a `/`-separated path and folds `..` into
/// its predecessor.
fn normalize_path(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." if out.last().is_some_and(|last| *last != "..") => {
                out.pop();
            }
            _ => out.push(segment),
        }
    }
    out.join("/")
}

fn read_dir_sorted(dir: &Path) -> Result<Vec<PathBuf>, CatalogError> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|source| CatalogError::Io {
            path: dir.display().to_string(),
            source,
        })?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    Ok(entries)
}

fn walk_files(dir: &Path) -> Result<Vec<PathBuf>, CatalogError> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in read_dir_sorted(&d)? {
            if entry.is_dir() {
                let name = file_name_string(&entry);
                if !name.starts_with('.') {
                    stack.push(entry);
                }
            } else {
                out.push(entry);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn file_name_string(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coords(component: &str, module: &str, family: Family, path: &str) -> Coords {
        Coords {
            component: component.to_string(),
            version: None,
            module: module.to_string(),
            family,
            path: path.to_string(),
        }
    }

    #[test]
    fn url_rules() {
        assert_eq!(
            ContentCatalog::url_for(&coords("html5", "ROOT", Family::Page, "index.adoc")),
            Some("html5/index.html".to_string())
        );
        assert_eq!(
            ContentCatalog::url_for(&coords("html5", "api", Family::Page, "options.adoc")),
            Some("html5/api/options.html".to_string())
        );
        assert_eq!(
            ContentCatalog::url_for(&coords("ROOT", "ROOT", Family::Page, "index.adoc")),
            Some("index.html".to_string())
        );
        assert_eq!(
            ContentCatalog::url_for(&coords("html5", "cli", Family::Image, "pipe.png")),
            Some("html5/cli/_images/pipe.png".to_string())
        );
        assert_eq!(
            ContentCatalog::url_for(&coords("html5", "ROOT", Family::Partial, "hdr.adoc")),
            None
        );

        let mut versioned = coords("html5", "ROOT", Family::Page, "index.adoc");
        versioned.version = Some("1.4".to_string());
        assert_eq!(
            ContentCatalog::url_for(&versioned),
            Some("html5/1.4/index.html".to_string())
        );
    }

    #[test]
    fn scans_and_resolves_a_source_tree() {
        let dir = std::env::temp_dir().join(format!("bokfell-model-test-{}", std::process::id()));
        let module = dir.join("modules/ROOT");
        std::fs::create_dir_all(module.join("pages/sub")).unwrap();
        std::fs::create_dir_all(module.join("partials")).unwrap();
        std::fs::create_dir_all(dir.join("modules/api/pages")).unwrap();
        std::fs::write(
            dir.join("antora.yml"),
            "name: html5\nversion: ~\nnav:\n- modules/ROOT/nav.adoc\n",
        )
        .unwrap();
        std::fs::write(module.join("nav.adoc"), "* xref:index.adoc[]\n").unwrap();
        std::fs::write(module.join("pages/index.adoc"), "= Index\n").unwrap();
        std::fs::write(module.join("pages/sub/deep.adoc"), "= Deep\n").unwrap();
        std::fs::write(module.join("partials/hdr.adoc"), "shared\n").unwrap();
        std::fs::write(dir.join("modules/api/pages/options.adoc"), "= Options\n").unwrap();

        let mut catalog = ContentCatalog::new();
        catalog.scan_source(&dir).unwrap();

        assert_eq!(catalog.components().len(), 1);
        assert_eq!(catalog.files_of(Family::Page).count(), 3);
        assert_eq!(catalog.files_of(Family::Nav).count(), 1);

        let from = coords("html5", "ROOT", Family::Page, "index.adoc");

        // Same-module page reference.
        let hit = catalog
            .resolve(
                &ResourceRef::parse("sub/deep.adoc").unwrap(),
                &from,
                Family::Page,
            )
            .unwrap();
        assert_eq!(hit.url.as_deref(), Some("html5/sub/deep.html"));

        // Cross-module reference.
        let hit = catalog
            .resolve(
                &ResourceRef::parse("api:options.adoc").unwrap(),
                &from,
                Family::Page,
            )
            .unwrap();
        assert_eq!(hit.url.as_deref(), Some("html5/api/options.html"));

        // Partial by family coordinate.
        let hit = catalog
            .resolve(
                &ResourceRef::parse("partial$hdr.adoc").unwrap(),
                &from,
                Family::Page,
            )
            .unwrap();
        assert_eq!(hit.coords.family, Family::Partial);
        assert_eq!(hit.url, None);

        // `./`-relative reference from a subdirectory page.
        let from_deep = coords("html5", "ROOT", Family::Page, "sub/deep.adoc");
        let hit = catalog
            .resolve(
                &ResourceRef::parse("./deep.adoc").unwrap(),
                &from_deep,
                Family::Page,
            )
            .unwrap();
        assert_eq!(hit.coords.path, "sub/deep.adoc");

        // `..` segments collapse, clamped at the family root.
        for (target, path) in [
            ("./../index.adoc", "index.adoc"),
            ("../index.adoc", "index.adoc"),
            ("sub/../sub/deep.adoc", "sub/deep.adoc"),
            ("ROOT:./deep.adoc", "sub/deep.adoc"),
        ] {
            let hit = catalog
                .resolve(
                    &ResourceRef::parse(target).unwrap(),
                    &from_deep,
                    Family::Page,
                )
                .unwrap_or_else(|| panic!("{target} resolves"));
            assert_eq!(hit.coords.path, path, "{target}");
        }

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn display_versions() {
        let label = |yaml: &str| {
            Component {
                desc: serde_norway::from_str(yaml).unwrap(),
                roots: Vec::new(),
            }
            .display_version()
        };
        assert_eq!(label("name: a"), "default");
        assert_eq!(label("{name: a, version: '2.0'}"), "2.0");
        assert_eq!(label("{name: a, version: '2.0', prerelease: true}"), "2.0");
        assert_eq!(
            label("{name: a, version: '2.0', prerelease: Beta}"),
            "2.0 Beta"
        );
        assert_eq!(
            label("{name: a, version: '2.0', prerelease: -rc.1}"),
            "2.0-rc.1"
        );
        assert_eq!(label("{name: a, prerelease: dev}"), "dev");
        assert_eq!(
            label("{name: a, version: '2.0', prerelease: Beta, display_version: Two}"),
            "Two"
        );
    }

    #[test]
    fn versionless_coordinate_resolves() {
        let base = std::env::temp_dir().join(format!("bokfell-blank-test-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        for (dir, version) in [("a", "~"), ("b", "'1.0'")] {
            let root = base.join(dir);
            std::fs::create_dir_all(root.join("modules/ROOT/pages")).unwrap();
            std::fs::write(
                root.join("antora.yml"),
                format!("name: demo\nversion: {version}\n"),
            )
            .unwrap();
            std::fs::write(root.join("modules/ROOT/pages/index.adoc"), "= Index\n").unwrap();
        }
        let mut catalog = ContentCatalog::new();
        catalog.scan_source(&base.join("a")).unwrap();
        catalog.scan_source(&base.join("b")).unwrap();

        let from = Coords {
            version: Some("1.0".to_string()),
            ..coords("demo", "ROOT", Family::Page, "index.adoc")
        };
        for target in ["_@demo::index.adoc", "_@index.adoc"] {
            let hit = catalog
                .resolve(&ResourceRef::parse(target).unwrap(), &from, Family::Page)
                .unwrap_or_else(|| panic!("{target} resolves"));
            assert_eq!(hit.coords.version, None, "{target}");
        }
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn follows_antoras_file_classification() {
        let dir =
            std::env::temp_dir().join(format!("bokfell-classify-test-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let write = |path: &str| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "content\n").unwrap();
        };
        for path in [
            "modules/ROOT/pages/index.adoc",
            "modules/ROOT/pages/index.adoc~",
            "modules/ROOT/pages/notes.txt",
            "modules/ROOT/pages/_hidden.adoc",
            "modules/ROOT/pages/_drafts/next.adoc",
            "modules/ROOT/pages/nav.adoc",
            "modules/ROOT/images/_src/logo.png",
            "modules/ROOT/images/logo.png",
            "modules/ROOT/images/README",
            "modules/ROOT/attachments/LICENSE",
            "modules/_extra/pages/more.adoc",
        ] {
            write(path);
        }
        std::fs::write(
            dir.join("antora.yml"),
            "name: demo\nversion: ~\nnav:\n- modules/ROOT/pages/./nav.adoc\n\
             - modules/ROOT/images/../pages//nav.adoc\n",
        )
        .unwrap();

        let mut catalog = ContentCatalog::new();
        catalog.scan_source(&dir).unwrap();

        let mut published: Vec<&str> = catalog
            .files()
            .iter()
            .filter_map(|f| f.url.as_deref())
            .collect();
        published.sort_unstable();
        assert_eq!(
            published,
            [
                "demo/_attachments/LICENSE",
                "demo/_extra/more.html",
                "demo/_images/logo.png",
                "demo/index.html",
            ]
        );

        // Private files stay addressable, for `include::page$_hidden.adoc[]`.
        let from = coords("demo", "ROOT", Family::Page, "index.adoc");
        let hidden = catalog
            .resolve(
                &ResourceRef::parse("page$_hidden.adoc").unwrap(),
                &from,
                Family::Partial,
            )
            .unwrap();
        assert_eq!(hidden.url, None);

        assert_eq!(catalog.files_of(Family::Nav).count(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn merges_a_distributed_component_version() {
        let base =
            std::env::temp_dir().join(format!("bokfell-distributed-test-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let write = |path: &str, content: &str| {
            let path = base.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        };
        write(
            "a/antora.yml",
            "name: demo\nversion: '1.0'\ntitle: First\ndisplay_version: One\n\
             nav:\n- modules/ROOT/nav.adoc\n",
        );
        write("a/modules/ROOT/nav.adoc", "* xref:index.adoc[]\n");
        write("a/modules/ROOT/pages/index.adoc", "= Index\n");

        // The second source overrides only the keys it states, and its nav
        // list names a file that lives in the first source, a file twice,
        // and a file that no source has.
        write(
            "b/antora.yml",
            "name: demo\nversion: '1.0'\ntitle: Second\n\
             nav:\n- modules/api/nav.adoc\n- modules/ROOT/nav.adoc\n- modules/api/nav.adoc\n- gone.adoc\n",
        );
        write("b/modules/api/nav.adoc", "* xref:options.adoc[]\n");
        write("b/modules/api/pages/options.adoc", "= Options\n");

        let mut catalog = ContentCatalog::new();
        let first = catalog.scan_source(&base.join("a")).unwrap();
        let second = catalog.scan_source(&base.join("b")).unwrap();
        assert_eq!(first, second);

        assert_eq!(catalog.versions_of("demo").len(), 1);
        let component = &catalog.components()[0];
        assert_eq!(component.desc.title(), "Second");
        assert_eq!(component.desc.display_version.as_deref(), Some("One"));
        assert_eq!(component.desc.version.as_deref(), Some("1.0"));
        assert_eq!(catalog.files_of(Family::Page).count(), 2);

        let navs: Vec<&PathBuf> = catalog.files_of(Family::Nav).map(|f| &f.src_path).collect();
        assert_eq!(
            navs,
            [
                &base.join("b/modules/api/nav.adoc"),
                &base.join("a/modules/ROOT/nav.adoc"),
                &base.join("a/gone.adoc"),
            ]
        );
        for file in catalog.files() {
            assert_eq!(catalog.get(&file.coords).unwrap().src_path, file.src_path);
        }

        // The same page in both sources is still a conflict.
        write("c/antora.yml", "name: demo\nversion: '1.0'\n");
        write("c/modules/ROOT/pages/index.adoc", "= Other\n");
        assert!(matches!(
            catalog.scan_source(&base.join("c")),
            Err(CatalogError::DuplicateResource(_))
        ));

        // So is the same navigation file.
        write("d/antora.yml", "name: demo\nversion: '1.0'\n");
        write("d/modules/api/nav.adoc", "* Other\n");
        let mut catalog = ContentCatalog::new();
        catalog.scan_source(&base.join("b")).unwrap();
        assert!(matches!(
            catalog.scan_source(&base.join("d")),
            Err(CatalogError::DuplicateResource(_))
        ));

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn component_qualified_references_resolve_to_latest_version() {
        let base = std::env::temp_dir().join(format!("bokfell-latest-test-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();

        // Scan order deliberately puts the OLDER version first, so scan
        // order and version order disagree.
        for version in ["1.0.0", "2.0.0"] {
            let root = base.join(version);
            std::fs::create_dir_all(root.join("modules/ROOT/pages")).unwrap();
            std::fs::write(root.join("antora.yml"), "name: demo\nversion: ~\n").unwrap();
            std::fs::write(root.join("modules/ROOT/pages/index.adoc"), "= Index\n").unwrap();
        }

        let mut catalog = ContentCatalog::new();
        catalog
            .scan_source_versioned(&base.join("1.0.0"), Some("1.0.0"))
            .unwrap();
        catalog
            .scan_source_versioned(&base.join("2.0.0"), Some("2.0.0"))
            .unwrap();

        let from_old = Coords {
            component: "demo".to_string(),
            version: Some("1.0.0".to_string()),
            module: "ROOT".to_string(),
            family: Family::Page,
            path: "index.adoc".to_string(),
        };

        // A component-qualified reference without a version — even naming
        // the referencing page's own component — routes to the latest
        // version, not the scan-first one and not the source version.
        let hit = catalog
            .resolve(
                &ResourceRef::parse("demo::index.adoc").unwrap(),
                &from_old,
                Family::Page,
            )
            .unwrap();
        assert_eq!(hit.coords.version.as_deref(), Some("2.0.0"));
        assert_eq!(hit.url.as_deref(), Some("demo/2.0.0/index.html"));

        // Without a component coordinate, the reference stays within the
        // referencing version.
        let hit = catalog
            .resolve(
                &ResourceRef::parse("index.adoc").unwrap(),
                &from_old,
                Family::Page,
            )
            .unwrap();
        assert_eq!(hit.coords.version.as_deref(), Some("1.0.0"));

        std::fs::remove_dir_all(&base).ok();
    }
}
