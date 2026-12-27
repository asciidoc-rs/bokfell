//! The URL a site is published at (`site.url` in the playbook).

use serde::{de::Error as _, Deserialize, Deserializer};

/// Where the site is published: an absolute HTTP(S) URL, or only the path
/// it is served under (`/docs`), for a site whose host isn't known.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SiteUrl {
    /// The value as the playbook states it.
    stated: String,
    /// Length of the scheme and host in `stated`; 0 when it is a path.
    origin_len: usize,
}

impl SiteUrl {
    /// Parses a `site.url` value. The error says what a valid value is.
    pub fn parse(value: &str) -> Result<Self, String> {
        let invalid = || {
            format!(
                "site.url must be an http:// or https:// URL, or a path starting with `/`, \
                 without a query or fragment: {value:?}"
            )
        };
        if value.contains(|c: char| c.is_whitespace() || matches!(c, '?' | '#')) {
            return Err(invalid());
        }

        let origin_len = match value.split_once("://") {
            Some((scheme, rest))
                if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") =>
            {
                let host = rest.split('/').next().unwrap_or_default();
                if host.is_empty() {
                    return Err(invalid());
                }
                scheme.len() + "://".len() + host.len()
            }
            None if value.starts_with('/') && !value.starts_with("//") => 0,
            _ => return Err(invalid()),
        };
        Ok(SiteUrl {
            stated: value.to_string(),
            origin_len,
        })
    }

    /// The value as the playbook states it.
    pub fn as_str(&self) -> &str {
        &self.stated
    }

    /// The path of the site root, with a trailing slash (`/` or `/docs/`),
    /// percent-encoded where the playbook doesn't have it so already.
    pub fn root_path(&self) -> String {
        let path = self.stated[self.origin_len..].trim_end_matches('/');
        format!("{}/", encode(path, b"%"))
    }

    /// The absolute URL of a site-root-relative one, percent-encoded.
    /// `None` when only the site's path is known.
    pub fn absolute(&self, url: &str) -> Option<String> {
        if self.origin_len == 0 {
            return None;
        }
        Some(format!(
            "{}{}{}",
            &self.stated[..self.origin_len],
            self.root_path(),
            encode_path(url)
        ))
    }
}

impl<'de> Deserialize<'de> for SiteUrl {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

/// Percent-encodes a file path for use in a URL, keeping `/` and the other
/// characters that stand for themselves in a URL path (RFC 3986).
pub(crate) fn encode_path(path: &str) -> String {
    encode(path, b"")
}

fn encode(path: &str, also_keep: &[u8]) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric()
            || b"/-._~!$&'()*+,;=:@".contains(&byte)
            || also_keep.contains(&byte)
        {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_urls_and_root_paths() {
        for (value, root_path, page) in [
            ("https://ex.org", "/", Some("https://ex.org/a/b.html")),
            ("https://ex.org/", "/", Some("https://ex.org/a/b.html")),
            (
                "http://ex.org:81/x/y/",
                "/x/y/",
                Some("http://ex.org:81/x/y/a/b.html"),
            ),
            (
                "https://ex.org/d\u{e9}/%C3%A9",
                "/d%C3%A9/%C3%A9/",
                Some("https://ex.org/d%C3%A9/%C3%A9/a/b.html"),
            ),
            ("/docs", "/docs/", None),
            ("/", "/", None),
        ] {
            let url = SiteUrl::parse(value).unwrap();
            assert_eq!(url.as_str(), value);
            assert_eq!(url.root_path(), root_path, "{value}");
            assert_eq!(url.absolute("a/b.html").as_deref(), page, "{value}");
        }
    }

    #[test]
    fn rejects_other_values() {
        for value in [
            "",
            "ex.org",
            "//ex.org",
            "ftp://ex.org",
            "https://",
            "https:///docs",
            "https://ex.org/?a=b",
            "https://ex.org/#a",
            "https://ex.org/a b",
        ] {
            assert!(SiteUrl::parse(value).is_err(), "{value}");
        }
    }

    #[test]
    fn encodes_paths() {
        let url = SiteUrl::parse("https://ex.org").unwrap();
        assert_eq!(
            url.absolute("c++/é 100%?#.html").as_deref(),
            Some("https://ex.org/c++/%C3%A9%20100%25%3F%23.html")
        );
    }
}
