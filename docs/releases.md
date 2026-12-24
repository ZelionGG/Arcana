# Release Arcana for Linux x86_64

## Prepare the version

1. Set the package version in `Cargo.toml`. Run `cargo check` to update the Arcana entry in `Cargo.lock`. Review the lockfile diff and run `cargo test --locked`.
2. Use a stable version such as `0.1.0` or a preview such as `0.2.0-alpha.1`, `0.2.0-beta.1` or `0.2.0-rc.1`. The tag adds a leading `v`. The Arch build substitutes the version in a temporary PKGBUILD and uses e.g. `0.2.0rc1` with package release 1.
3. Merge the reviewed changes into main. Keep `dist/` out of Git.

## Rehearse without publishing (optional)

Once the workflow is on the default branch, open **Actions → release → Run workflow**, select the intended branch and run it. A manual run always skips publication, including when dispatched against a tag.

Review `CHANGELOG.md` in the **release-notes** artifact. The workflow renders only the English text from the [in-app release notes](../changelog/README.md). Preview tags use the base version’s notes and omit the stable release date.

Download the **release-files** artifact. Unzip it into an empty directory and run `sha256sum --check SHA256SUMS`. Expect three OK lines. GitHub artifact downloads lose executable permissions. Run `chmod +x arcana-*.AppImage` before testing.

The Ubuntu 24.04 job runs the shared CI checks, builds the AppImage and tarball, and tests both. The Arch job builds and installs the package inside a disposable container. Each smoke test uses a temporary home and checks the expected usage error from `arcana --launch` without a game ID. Before the first public release, also check the window, controller input, trailers and a game launch on a desktop. The tarball depends on host libraries and may need a newer glibc on older distributions.

## Publish a release

Confirm that the tag does not already exist. You can push a tag directly or rehearse first. To publish the files you tested, tag the exact commit from the latest successful rehearsal. For example, from a clean checkout of main for 0.1.0, run

```sh
git rev-parse HEAD
git tag -a v0.1.0 -m "Arcana 0.1.0"
git push origin refs/tags/v0.1.0
```

The tag workflow checks the latest successful manual release run for the exact tagged commit. If **release-files** is available, the workflow reuses it and links to the run in the job summary. If there is no matching run or the artifact is missing or expired, the workflow builds and tests all three packages before publishing.

Only the publish job has write access. It recomputes the three checksums, compares them with SHA256SUMS and publishes the four files with English notes regenerated for the tag. API errors, failed downloads, incomplete packages and checksum mismatches stop publication. Investigate the failure before retrying.

Preview tags produce GitHub prereleases. Check the notes, assets and prerelease status on [Releases](https://github.com/ZelionGG/Arcana/releases).

If a build fails, inspect the failing job and retry transient failures. If publication fails, check for an existing draft and verify its files before publishing or discarding it. For a code fix, release a new version. Never move a published tag.

## Check the Arch cache

The first run builds dependencies from scratch. To warm the cache before tagging, run the manual workflow on main. Check the Arch job’s cache restore log on the next run. The cache key includes the installed Rust, Clang, glibc and GStreamer versions, Cargo configuration and lockfile. A lockfile change can reuse compatible dependencies from a previous build. Cargo removes Arcana’s own build outputs before saving the cache. System packages are installed on every run.

## Maintain the build tools

When updating linuxdeploy or its GStreamer plugin, review the upstream release or commit and refresh its SHA-256 in `packaging/make-appimage.sh`. Update the Arch image digest in `.github/workflows/release.yml` periodically and rehearse the change. Arch updates system packages during the build, so two builds of one commit can differ. The checksums detect damaged downloads and do not provide a publisher signature.
