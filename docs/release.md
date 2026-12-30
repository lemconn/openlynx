# Releasing OpenLynx

The release contains one binary per target with the same embedded console (`openlynx-{linux,macos,windows}-{amd64,arm64}`, with `.exe` on Windows). GitHub Actions builds static musl binaries for Linux amd64 and arm64, macOS binaries for Apple Silicon and Intel, and Windows binaries for amd64 and arm64. Each release includes a `SHA256SUMS.txt` manifest covering every binary.

The public installer URLs `https://openlynx.lemconn.com/install.sh` and `https://openlynx.lemconn.com/install.ps1` redirect to the scripts on `master`. Merging a script change updates the installer used with the current Latest release. [Unix installer](../scripts/install.sh) · [Windows installer](../scripts/install.ps1)

## Prepare a version

1. *(Optional, for major/minor releases; skip for patch releases.)* If the bundled provider catalog needs updating, run `make provider-sync` and merge that update in a separate PR first.
2. Start a temporary `chore/release-vX.Y.Z` branch from the tested `master` revision. Choose a previously unused version and tag.
3. Set `[workspace.package].version` in `Cargo.toml` and `version` in `console/package.json` to `X.Y.Z`. Refresh the workspace entries in `Cargo.lock` with `cargo update -w` and inspect the diff.
4. Verify locally with `make check` to confirm formatting, console lint/build, lockfile consistency, and workspace compilation. Pull request CI automatically runs the full `make release-check` suite (workspace tests, release binary, local upstreams, and Chromium); run `make release-check` locally only when extra cross-platform pre-push verification is desired. [Testing guide](testing/README.md)
5. Commit, push `chore/release-vX.Y.Z`, and merge its PR into `master` after CI passes. Optionally trigger a manual `workflow_dispatch` run of the release workflow on the candidate to build and validate its artifacts before publication.

## Publish a new tag

1. Pull the updated `master` commit and create both the permanent `release/vX.Y.Z` branch and the `vX.Y.Z` tag on that exact merged commit, then push both together:
   ```sh
   git checkout master && git pull
   git branch release/vX.Y.Z
   git tag vX.Y.Z
   git push origin release/vX.Y.Z vX.Y.Z
   ```
   Creating `release/vX.Y.Z` after the PR merges keeps the release branch aligned with `vX.Y.Z` even when `master` uses squash merges.
2. The tag event checks the console version and each binary’s `--version` against the tag. The workflow tests the packaged Linux x86-64 GNU and musl binaries, generates and rechecks the checksum manifest, then creates a new GitHub Release with generated notes and verified assets. GitHub marks this release as Latest, which the installers follow when no version is specified. The historical GitHub Releases are publication records.
3. Curate the published release notes from the commits since the previous tag and update the GitHub Release with `gh release edit vX.Y.Z --notes-file <file>` (or in the GitHub UI).

To inspect an individual download, verify its entry in `SHA256SUMS.txt` and run `openlynx version` (or `openlynx --version`). On Unix, mark the downloaded binary executable before running it. For a full local acceptance run, set `OPENLYNX_BINARY` to that file’s absolute path and run `make smoke`. [Release workflow](../.github/workflows/release.yml)
