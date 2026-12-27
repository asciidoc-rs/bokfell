//! Building navigation trees from `nav.adoc` files.
//!
//! A nav file is plain AsciiDoc whose top-level unordered lists become the
//! component's menu. Antora converts the file and scrapes the resulting
//! HTML; with a real AST we walk the parsed lists directly: each item's
//! principal text carries the xref (or plain text) that becomes the entry.

use asciidoc_parser::{
    blocks::{Block, FindBlocks, IsBlock, ListItem},
    inlines::{InlineNode, RefVariant},
    Document,
};
use bokfell_model::{ContentCatalog, Coords, Family, NavItem, NavTree, ResourceRef};

use crate::{inline_text::inline_text, resolver::SiteIndex};

/// What nav entries resolve against, and where the targets that don't are
/// reported.
pub(crate) struct NavContext<'a> {
    pub catalog: &'a ContentCatalog,
    pub index: &'a SiteIndex,
    pub coords: &'a Coords,
    pub unresolved: Vec<String>,
}

/// Appends the top-level lists of one parsed nav file to `tree`.
pub(crate) fn extend_tree(tree: &mut NavTree, document: &Document, context: &mut NavContext<'_>) {
    for block in document.child_blocks() {
        if let Block::List(list) = block {
            // A titled list is one entry, with the list's items below it.
            let mut titled = list.title_content().map(|title| {
                let mut entry = NavItem {
                    html: title.rendered().to_string(),
                    ..Default::default()
                };
                fill_from_inlines(&mut entry, title.inlines(), context);
                entry
            });
            let items = match &mut titled {
                Some(entry) => &mut entry.children,
                None => &mut tree.items,
            };
            for child in list.child_blocks() {
                if let Block::ListItem(item) = child {
                    items.extend(nav_item(item, context));
                }
            }
            tree.items.extend(titled);
        }
    }
}

fn nav_item<'src>(item: &'src ListItem<'src>, context: &mut NavContext<'_>) -> Option<NavItem> {
    let mut entry = NavItem::default();

    for child in item.child_blocks() {
        match child {
            // The first simple block is the item's principal text.
            Block::Simple(simple) if entry.html.is_empty() => {
                if let Some(inlines) = simple.inlines() {
                    fill_from_inlines(&mut entry, inlines, context);
                }
                if let Some(html) = simple.rendered_content() {
                    entry.html = html.to_string();
                }
            }

            // Nested lists are the item's children.
            Block::List(list) => {
                for nested in list.child_blocks() {
                    if let Block::ListItem(nested_item) = nested {
                        if let Some(child_entry) = nav_item(nested_item, context) {
                            entry.children.push(child_entry);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if entry.html.is_empty() && entry.text.is_empty() && entry.children.is_empty() {
        return None;
    }
    Some(entry)
}

/// Fills an entry's text and destination from the principal's inline nodes:
/// the first cross-reference (or link) wins; otherwise the entry is an
/// unlinked category label.
fn fill_from_inlines(
    entry: &mut NavItem,
    inlines: &[InlineNode<'_>],
    context: &mut NavContext<'_>,
) {
    entry.text = inline_text(inlines).trim().to_string();

    for node in inlines {
        if let InlineNode::Ref(reference) = node {
            match reference.variant {
                RefVariant::Xref => {
                    let target = reference.target.as_ref();
                    let (path_part, fragment) = match target.split_once('#') {
                        Some((path, fragment)) => (path, Some(fragment)),
                        None => (target, None),
                    };
                    let published = ResourceRef::parse(path_part)
                        .and_then(|r| context.index.resolve(context.catalog, &r, context.coords))
                        .and_then(|file| Some((file, file.url.as_deref()?)));
                    if let Some((file, url)) = published {
                        entry.url = Some(match fragment {
                            Some(fragment) => format!("{url}#{fragment}"),
                            None => url.to_string(),
                        });
                        entry.is_page = file.coords.family == Family::Page;

                        // An xref with no supplied text takes the target
                        // page's title.
                        if reference.children.is_empty() {
                            if let Some(info) = context.index.get(&file.coords) {
                                if let Some(label) = &info.nav_text {
                                    entry.text = label.clone();
                                }
                            }
                        }
                    } else {
                        context.unresolved.push(target.to_string());
                    }

                    // With no text and no title to take, the target names
                    // the entry.
                    if entry.text.is_empty() {
                        entry.text = target.to_string();
                    }
                }
                RefVariant::Link => {
                    entry.url = Some(reference.target.to_string());
                }

                // `RefVariant` is non-exhaustive; an unknown kind of
                // reference leaves the entry an unlinked label.
                _ => {}
            }
            break;
        }
    }
}
