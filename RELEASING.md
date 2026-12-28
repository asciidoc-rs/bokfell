# Releasing Bokfell

All workspace crates share one version, set in `[workspace.package]` in the
root `Cargo.toml`. [release-plz](https://release-plz.dev) manages it, together
with the matching `version` requirements between the crates and
`CHANGELOG.md`. Don't edit any of these by hand.

## Making a release

1. On every push to `main`, the
   [Release-plz workflow](.github/workflows/release-plz.yml) opens or updates
   a pull request named `chore: release v<version>`. It appears once there is
   something to release: a `feat`, `fix` or `update` commit, or a breaking
   change (`!`) of any type.
2. Review the version and the changelog in that pull request, and merge it
   when you want to release. Nothing is published until then.
3. The merge publishes every crate to crates.io in dependency order, then
   pushes the `v<version>` tag and creates the GitHub release.
4. The tag starts the [Release workflow](.github/workflows/release.yml), which
   attaches `bokfell` archives for Linux (x86_64), macOS (arm64 and x86_64)
   and Windows (x86_64), each with a SHA-256 checksum. Each platform attaches
   its own files, so a stuck runner doesn't hold back the others. The workflow
   refuses to build unless the tag matches the workspace version and the tagged
   commit is on `main`.

If publishing stops partway, re-run the failed job. It skips crates that are
already published. If the CLI was published but its tag is missing, push the
tag by hand: `git tag v<version>`, then `git push origin v<version>`.

## Setup

- **GitHub:** the repository secret `RELEASE_PLZ_TOKEN` holds a fine-grained
  personal access token for this repository with read and write access to
  Contents and Pull requests. The default `GITHUB_TOKEN` isn't enough, because
  tags and pull requests it creates don't start other workflows.
- **crates.io:** publishing uses
  [trusted publishing](https://crates.io/docs/trusted-publishing), so there is
  no crates.io token to store. Every crate needs a GitHub trusted publisher, at
  `https://crates.io/crates/<crate>/settings/new-trusted-publisher`:

  | Field | Value |
  | --- | --- |
  | Repository owner | `asciidoc-rs` |
  | Repository name | `bokfell` |
  | Workflow filename | `release-plz.yml` |
  | Environment | (leave empty) |

## The first release

Trusted publishing can't create a crate, so the first version is published with
the organization's crates.io token, `CRATES_IO_SECRET`, by a temporary workflow.
The token needs the `publish-new` scope.

1. Run the [First publish workflow](https://github.com/asciidoc-rs/bokfell/actions/workflows/first-publish.yml)
   on `main`. It publishes all nine crates and pushes the version tag, which
   builds the binaries and creates the GitHub release. crates.io accepts five
   new crates at once and then one more every ten minutes, so it takes about 40
   minutes. If it fails partway, re-run it: it skips crates that are already
   published.
2. Add the trusted publisher to all nine crates, as described under
   [Setup](#setup).
3. Delete `.github/workflows/first-publish.yml` and this section.

## Adding a crate

Add the new crate to `release-plz.toml`, both as a `[[package]]` and in
`changelog_include`. The first release that includes it stops when it reaches
the new crate. Publish that crate by hand from `main`, add its trusted
publisher, and re-run the failed job to publish the rest.
