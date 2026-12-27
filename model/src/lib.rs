//! Content model for the Bokfell documentation site generator.
//!
//! This crate holds the pieces of the pipeline that know what a site *is*
//! without knowing how it is rendered: the playbook and `antora.yml`
//! descriptors, the component/version/module/family coordinate system,
//! resource IDs, the content catalog (files, output paths, URLs), and the
//! navigation model. See `PLAN.md` §5–§6 at the workspace root.
//!
//! Repository-side formats stay Antora-compatible: the standard directory
//! set (`antora.yml` + `modules/<module>/<family>/`), resource IDs, and the
//! URL construction rules follow Antora's documented behavior so content
//! written for Antora builds unchanged.

mod catalog;
mod descriptor;
mod nav;
mod origin;
mod playbook;
mod resource;
mod site_url;
mod versions;

pub use catalog::{CatalogError, Component, ContentCatalog, ContentRoot, Coords, VirtualFile};
pub use descriptor::{AsciiDocConfig, ComponentDescriptor, DescriptorError};
pub use nav::{NavItem, NavPosition, NavTree};
pub use origin::{public_repo_url, EditUrl, Origin, RefType};
pub use playbook::{
    path_glob_match, CoverageConfig, Playbook, PlaybookError, RuntimeConfig, ScanConfig,
    SourceConfig,
};
pub use resource::{relative_url, Family, ResourceRef};
pub use site_url::SiteUrl;
pub use versions::{version_from_refname, version_order};
