//! Where a content source's files come from, and the links to edit them.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};

use crate::site_url::encode_path;

/// The kind of git ref a source was read from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefType {
    /// A branch, or a detached `HEAD`.
    Branch,
    /// A tag.
    Tag,
}

/// The git origin of one content root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Origin {
    /// The repository's URL: see [`public_repo_url`].
    pub url: String,
    /// The branch or tag name; `HEAD` when detached.
    pub refname: String,
    /// What `refname` names.
    pub reftype: RefType,
    /// The commit the ref resolved to. `None` for files read from a
    /// worktree, which may differ from every commit.
    pub refhash: Option<String>,
    /// The content root's path in the repository, `/`-separated.
    pub start_path: String,
    /// The worktree's root directory, for files read from one.
    pub worktree: Option<PathBuf>,
}

/// The `edit_url` playbook key: how pages link to their source.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum EditUrl {
    /// Derive the link when the repository is on a known host.
    #[default]
    Auto,
    /// No links.
    Disabled,
    /// A URL with `{web_url}`, `{refname}`, `{reftype}`, `{refhash}`, and
    /// `{path}` placeholders.
    Pattern(String),
}

impl<'de> Deserialize<'de> for EditUrl {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Stated {
            Flag(bool),
            Pattern(String),
        }
        Ok(match Option::<Stated>::deserialize(deserializer)? {
            None | Some(Stated::Flag(true)) => EditUrl::Auto,
            Some(Stated::Flag(false)) => EditUrl::Disabled,
            Some(Stated::Pattern(pattern)) if pattern.is_empty() => EditUrl::Disabled,
            Some(Stated::Pattern(pattern)) => EditUrl::Pattern(pattern),
        })
    }
}

impl EditUrl {
    /// The link to edit the file at `path` within its content root.
    ///
    /// `None` when links are disabled, the host is unknown, or a pattern
    /// asks for something the source doesn't have.
    pub fn for_file(&self, origin: Option<&Origin>, path: &str) -> Option<String> {
        let path = match origin {
            Some(origin) if !origin.start_path.is_empty() => {
                encode_path(&format!("{}/{path}", origin.start_path))
            }
            _ => encode_path(path),
        };
        match self {
            EditUrl::Disabled => None,
            EditUrl::Auto => {
                let origin = origin?;
                let web_url = web_url(&origin.url)?;
                let (_, location) = web_url.split_once("://")?;
                let refname = encode_path(&origin.refname);
                let (host, _) = location.split_once('/')?;
                let route = match (host, origin.reftype) {
                    ("github.com" | "gitlab.com", RefType::Branch) => format!("edit/{refname}"),
                    ("github.com" | "gitlab.com", RefType::Tag) => format!("blob/{refname}"),
                    ("bitbucket.org", _) => format!("src/{refname}"),
                    ("pagure.io", _) => format!("blob/{refname}/f"),
                    _ => return None,
                };
                Some(format!("https://{location}/{route}/{path}"))
            }
            EditUrl::Pattern(pattern) => {
                let mut out = String::new();
                let mut rest = pattern.as_str();
                while let Some(start) = rest.find('{') {
                    out.push_str(&rest[..start]);
                    rest = &rest[start..];
                    let Some(end) = rest.find('}') else { break };
                    match &rest[1..end] {
                        "path" => out.push_str(&path),
                        "web_url" => out.push_str(web_url(&origin?.url)?),
                        "refname" => out.push_str(&encode_path(&origin?.refname)),
                        "refhash" => out.push_str(origin?.refhash.as_deref()?),
                        "reftype" => out.push_str(origin?.reftype.as_str()),
                        _ => out.push_str(&rest[..=end]),
                    }
                    rest = &rest[end + 1..];
                }
                out.push_str(rest);
                Some(out)
            }
        }
    }
}

impl RefType {
    /// `branch` or `tag`.
    pub fn as_str(self) -> &'static str {
        match self {
            RefType::Branch => "branch",
            RefType::Tag => "tag",
        }
    }
}

/// The repository's page on its host, from its [`public_repo_url`].
fn web_url(repo_url: &str) -> Option<&str> {
    let is_web = repo_url.starts_with("https://") || repo_url.starts_with("http://");
    let url = repo_url.trim_end_matches('/');
    is_web.then(|| url.strip_suffix(".git").unwrap_or(url))
}

/// The form of a repository URL that can be shown on a page: SSH URLs
/// become HTTPS ones, credentials are dropped, and the path of a local
/// repository becomes a `file:` URL.
pub fn public_repo_url(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let (authority, path) = match rest.split_once('/') {
            Some((authority, path)) => (authority, format!("/{path}")),
            None => (rest, String::new()),
        };
        let host = authority.rsplit('@').next().unwrap_or(authority);
        if scheme == "ssh" {
            let host = host.split(':').next().unwrap_or(host);
            return format!("https://{host}{path}");
        }
        return format!("{scheme}://{host}{path}");
    }

    // `git@host:path` or `host:path`, unless a file has that name. As in git,
    // a slash before the colon means a path, and so does a single letter: that
    // is a Windows drive.
    if let Some((user_host, path)) = url.split_once(':') {
        let host = user_host.rsplit('@').next().unwrap_or(user_host);
        let is_host = !user_host.contains(['/', '\\'])
            && !host.is_empty()
            && (user_host.contains('@') || host.len() > 1);
        if is_host && !Path::new(url).exists() {
            return format!("https://{host}/{}", path.trim_start_matches('/'));
        }
    }

    let path = Path::new(url)
        .canonicalize()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| url.to_string());
    let path = path.replace('\\', "/");
    format!("file:///{}", path.trim_start_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(url: &str, reftype: RefType) -> Origin {
        Origin {
            url: public_repo_url(url),
            refname: "v1/x#y".to_string(),
            reftype,
            refhash: Some("abc123".to_string()),
            start_path: "docs".to_string(),
            worktree: None,
        }
    }

    #[test]
    fn derives_links_for_known_hosts() {
        for (repo, reftype, expected) in [
            (
                "https://github.com/a/b.git",
                RefType::Branch,
                Some("https://github.com/a/b/edit/v1/x%23y/docs/m/a%20b.adoc"),
            ),
            (
                "git@github.com:a/b.git",
                RefType::Tag,
                Some("https://github.com/a/b/blob/v1/x%23y/docs/m/a%20b.adoc"),
            ),
            (
                "ssh://git@gitlab.com:22/g/s/p",
                RefType::Branch,
                Some("https://gitlab.com/g/s/p/edit/v1/x%23y/docs/m/a%20b.adoc"),
            ),
            (
                "http://me:secret@bitbucket.org/a/b/",
                RefType::Branch,
                Some("https://bitbucket.org/a/b/src/v1/x%23y/docs/m/a%20b.adoc"),
            ),
            (
                "https://pagure.io/x.git",
                RefType::Tag,
                Some("https://pagure.io/x/blob/v1/x%23y/f/docs/m/a%20b.adoc"),
            ),
            ("https://example.org/a/b", RefType::Branch, None),
            ("https://github.com.example.org/a/b", RefType::Branch, None),
            ("/srv/github.com/repo", RefType::Branch, None),
        ] {
            assert_eq!(
                EditUrl::Auto
                    .for_file(Some(&origin(repo, reftype)), "m/a b.adoc")
                    .as_deref(),
                expected,
                "{repo}"
            );
        }
        assert_eq!(EditUrl::Auto.for_file(None, "a.adoc"), None);
    }

    #[test]
    fn expands_patterns() {
        let origin = origin("git@git.example.org:a/b.git", RefType::Tag);
        let pattern = |text: &str| EditUrl::Pattern(text.to_string());
        assert_eq!(
            pattern("{web_url}/{reftype}/{refname}/{refhash}/{path}?{x}{")
                .for_file(Some(&origin), "m/a.adoc")
                .as_deref(),
            Some("https://git.example.org/a/b/tag/v1/x%23y/abc123/docs/m/a.adoc?{x}{")
        );
        assert_eq!(EditUrl::Disabled.for_file(Some(&origin), "a.adoc"), None);

        // Without a repository, only the path is known.
        assert_eq!(
            pattern("https://ex.org/{path}")
                .for_file(None, "m/a.adoc")
                .as_deref(),
            Some("https://ex.org/m/a.adoc")
        );
        assert_eq!(pattern("{web_url}/{path}").for_file(None, "a.adoc"), None);
        let local = Origin {
            url: public_repo_url("/srv/repo"),
            ..origin
        };
        assert_eq!(
            pattern("{web_url}/{path}").for_file(Some(&local), "a.adoc"),
            None
        );
    }

    #[test]
    fn reads_the_playbook_key() {
        for (yaml, expected) in [
            ("true", EditUrl::Auto),
            ("~", EditUrl::Auto),
            ("false", EditUrl::Disabled),
            ("''", EditUrl::Disabled),
            ("'{path}'", EditUrl::Pattern("{path}".to_string())),
        ] {
            assert_eq!(serde_norway::from_str::<EditUrl>(yaml).unwrap(), expected);
        }
    }

    #[test]
    fn repo_urls_are_safe_to_publish() {
        for (url, expected) in [
            (
                "https://me:secret@ex.org:81/a.git",
                "https://ex.org:81/a.git",
            ),
            ("ssh://git@ex.org:22/a.git", "https://ex.org/a.git"),
            ("git@ex.org:/a/b.git", "https://ex.org/a/b.git"),
            ("ex.org:a/b.git", "https://ex.org/a/b.git"),
            ("./no:such/repo", "file:///./no:such/repo"),
            ("Q:/no/such/repo", "file:///Q:/no/such/repo"),
            ("/no/such/repo", "file:///no/such/repo"),
            ("file:///srv/repo", "file:///srv/repo"),
        ] {
            assert_eq!(public_repo_url(url), expected);
        }
    }
}
