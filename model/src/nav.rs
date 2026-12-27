//! The navigation model: ordered trees of links, one per component
//! version, built from the `nav.adoc` files registered in `antora.yml`.
//!
//! The *data* lives here; *building* a tree from a parsed nav file is the
//! render stage's job, since it needs the AsciiDoc parser.

/// One navigation entry.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NavItem {
    /// The entry's inline content as rendered HTML (link or plain text).
    /// For linked entries this is the full `<a …>` element.
    pub html: String,

    /// The plain-text label (link text or the text content).
    pub text: String,

    /// The destination as a site-root-relative URL, when the entry links
    /// to a page in the site.
    pub url: Option<String>,

    /// Whether the entry is a cross-reference to a page of the site, rather
    /// than to an attachment or image, or a link macro. Only such entries
    /// can be the previous or next page.
    pub is_page: bool,

    /// Child entries.
    pub children: Vec<NavItem>,
}

/// The navigation tree of one component version: the concatenation of its
/// registered nav files' top-level lists, in registration order.
#[derive(Clone, Debug, Default)]
pub struct NavTree {
    /// The top-level entries.
    pub items: Vec<NavItem>,
}

impl NavTree {
    /// Depth-first iteration over all entries.
    pub fn walk(&self) -> Vec<&NavItem> {
        fn push<'a>(item: &'a NavItem, out: &mut Vec<&'a NavItem>) {
            out.push(item);
            for child in &item.children {
                push(child, out);
            }
        }
        let mut out = Vec::new();
        for item in &self.items {
            push(item, &mut out);
        }
        out
    }

    /// Finds the page at `url` in the tree, by Antora's rules: its place is
    /// the first entry that leads to it, or to a section of it. `None` when
    /// no entry does.
    pub fn locate(&self, url: &str) -> Option<NavPosition<'_>> {
        let mut trail = Vec::new();
        if !find_trail(&self.items, url, &mut trail) {
            return None;
        }

        let entry = *trail.last()?;
        let pages: Vec<&NavItem> = self
            .walk()
            .into_iter()
            .filter(|item| item.page_url().is_some())
            .collect();
        let at = pages.iter().position(|item| std::ptr::eq(*item, entry))?;

        // Of several entries in a row for one page, the first one names it.
        let previous = at.checked_sub(1).map(|last| {
            let run = pages[..at]
                .iter()
                .rev()
                .take_while(|item| item.page_url() == pages[last].page_url())
                .count();
            pages[at - run]
        });
        let next = pages[at..]
            .iter()
            .find(|item| item.page_url() != Some(url))
            .copied();

        Some(NavPosition {
            trail,
            previous,
            next,
        })
    }

    /// The first entry that leads to a page of the site other than the one
    /// at `url`.
    pub fn first_page_after(&self, url: &str) -> Option<&NavItem> {
        self.walk()
            .into_iter()
            .find(|item| item.page_url().is_some_and(|page| page != url))
    }
}

impl NavItem {
    /// The URL of the page a page entry leads to, without the fragment.
    fn page_url(&self) -> Option<&str> {
        let url = self.url.as_deref().filter(|_| self.is_page)?;
        Some(url.split_once('#').map_or(url, |(page, _)| page))
    }
}

/// Where a page is in a [`NavTree`].
#[derive(Clone, Debug)]
pub struct NavPosition<'a> {
    /// The entries from the top level down to the page's own, which is last.
    pub trail: Vec<&'a NavItem>,

    /// The entry of the page before this one, in reading order.
    pub previous: Option<&'a NavItem>,

    /// The entry of the page after this one, in reading order.
    pub next: Option<&'a NavItem>,
}

/// Fills `trail` with the path to the first entry for the page at `url`.
fn find_trail<'a>(items: &'a [NavItem], url: &str, trail: &mut Vec<&'a NavItem>) -> bool {
    for item in items {
        trail.push(item);
        if item.page_url() == Some(url) || find_trail(&item.children, url, trail) {
            return true;
        }
        trail.pop();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str, url: Option<&str>, children: Vec<NavItem>) -> NavItem {
        NavItem {
            text: text.to_string(),
            url: url.map(str::to_string),
            is_page: url.is_some_and(|url| !url.contains("://")),
            children,
            ..Default::default()
        }
    }

    #[test]
    fn locates_pages_as_antora_does() {
        let tree = NavTree {
            items: vec![
                item("A", Some("a.html"), Vec::new()),
                item("A part", Some("a.html#part"), Vec::new()),
                item("Site", Some("https://example.org/"), Vec::new()),
                item(
                    "Group",
                    None,
                    vec![
                        item(
                            "B",
                            Some("b.html#top"),
                            vec![item("B again", Some("b.html"), Vec::new())],
                        ),
                        item("C", Some("c.html"), Vec::new()),
                    ],
                ),
                item("A again", Some("a.html"), Vec::new()),
            ],
        };
        let locate = |url: &str| {
            let found = tree.locate(url)?;
            let trail: Vec<&str> = found.trail.iter().map(|i| i.text.as_str()).collect();
            Some((
                trail.join(" > "),
                found.previous.map(|i| i.text.as_str()),
                found.next.map(|i| i.text.as_str()),
            ))
        };

        // The first entry counts, and a page is not its own neighbor.
        assert_eq!(locate("a.html"), Some(("A".to_string(), None, Some("B"))));
        assert_eq!(
            locate("b.html"),
            Some(("Group > B".to_string(), Some("A"), Some("C")))
        );
        assert_eq!(
            locate("c.html"),
            Some(("Group > C".to_string(), Some("B"), Some("A again")))
        );
        assert_eq!(locate("https://example.org/"), None);
        assert_eq!(locate("orphan.html"), None);

        assert_eq!(tree.first_page_after("a.html").unwrap().text, "B");
        assert_eq!(tree.first_page_after("orphan.html").unwrap().text, "A");
    }
}
