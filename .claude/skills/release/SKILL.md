---
description: Release a new version - pick its number and name, finalize the changelog, bump the version, push the tag that builds and drafts the GitHub release
disable-model-invocation: true
---

The tag push runs `.github/workflows/release-build.yml`: it checks the tag against the version and the changelog, tests, builds the packages and drafts a GitHub release with them. Design: `201-Cross-Platform Release Builds.md`.

## 1. Check the starting point

- The branch to release, and that `git status` holds nothing the user hasn't committed - the release commit must contain the release changes only.
- `## Unreleased` in `CHANGELOG.md` has entries. If it's empty, there is nothing to release: stop and say so.
- The last release: `git describe --tags --abbrev=0` and its section in `CHANGELOG.md`.

## 2. Choose the version, with the user

A version is a number and a friendly name naming its main new feature: `2.0.0-alpha.2 Node Editor`. Propose both from the `Unreleased` entries, and let the user decide.

- **A new main feature gets a new name and the next number; fixes and small changes keep the name and get a patch number.** Before 2.0.0 that is `alpha.N` (then `beta.N`) for a new name, and `alpha.N.M` for a patch of it (`2.0.0-alpha.1.2`). From 2.0.0 on, a new name bumps the minor (the major for something that changes how Coollab looks and feels), and a patch bumps the patch.
- The name goes into a folder name and a release title, so no quotes or other special characters.
- The tag is `v` + the number (`v2.0.0-alpha.2`), never the name.

## 3. Write the release notes, with the user

In `CHANGELOG.md`, the `Unreleased` section becomes the version's section:

- Rename the heading to `## <number> <name>`, and add a new empty `## Unreleased` (with its `### Highlights` and `### All changes`) above it.
- **Highlights**: a few lines for users, on what changed *for them* - draft them from All changes, then let the user rewrite them. Ask the user for images or GIFs to show the main features (an image link on its own line under its entry, as in v1's changelog).
- **All changes**: reread the list; merge entries about the same thing, and remove anything a user can't notice.
- **Contributors**: a `### Contributors` list closing the section, everyone with commits since the last tag by their commit name, most commits first (`git log <last tag>..HEAD --format="%an" | sort | uniq -c | sort -rn`) - ask the user whether to add anyone who helped without committing.

## 4. Bump the version

- `version` in `src/apps/editor/Cargo.toml` becomes the number, then `cargo metadata --format-version 1 > /dev/null` from `src/` updates `Cargo.lock`.
- Keep the version's project, which every later build must open: `cargo test -p editor --features test-support --lib write_this_release_s_project -- --ignored` from `src/` writes `src/apps/editor/fixtures/projects/<number>/`, which goes in the release commit.
- Grep the repo for the previous version number (`AGENTS.md`, `post-mortems/`, `obsidian-vault/`, `communication/`, the website) and update what should follow the current version, leaving history alone.

## 5. Benchmark it

On the dev machine, plugged in and out of power saving (both benches refuse budgets otherwise), from `src/`:

- `cargo bench --workspace --bench benchmark -- --verify-budgets --out ../benchmarks/<number>`: each bench writes its file in that folder (`tests.json`, `editor.json`).
- A budget over: measure again before anything (the bench already did once); a regression that persists is fixed before the release, or raised with `--update-budgets --allow-raise` and its reason, with the user.
- A machine with no timing budget yet: `--update-budgets` records them (`guidelines/profiling.md`).
- Compare against the previous release's files and those of a release about a year back, when they come from this machine (`--compare <folder>`, which refuses another machine's): tell the user what changed significantly.

The two JSON files go in the release commit.

## 6. Hand over the commit

Commit it as `🔖 [<number> <name>] Release`.

## 7. Push the tag

Once the release commit is pushed: `git tag v<number>` on it, then `git push origin v<number>`. **When the user wants it urgently**, the tag is annotated instead, `git tag -a v<number> -m urgent`: the release is drafted once the packages are built, without waiting for the tests, which run as a Tests run of their own on the tag.

Follow the run that starts (`gh run list --workflow=release-build.yml --limit 1`) until it ends:

- **Green**: give the user the draft release's link (`gh release view v<number> --json url`). They review it and publish it themselves.
- **Red**: nothing was published. Find the cause, fix it with the user, and once the fix is committed and pushed, move the tag onto it and push it again: `git tag -f v<number> && git push -f origin v<number>` (with `-a -m urgent` for an urgent one). Keep the same number - it was never released. A tag that fails because it doesn't match the version or has no changelog section means step 3 or 4 was skipped.

An urgent release's tests are followed too (`gh run list --workflow=test.yml --branch v<number> --limit 1`), until they end. Red, they call for a patch release once fixed: `/release` again, with the next `alpha.N.M`.

## 8. After the user publishes

Remind them, as a checklist:

- **Every version: an Instagram story or post**, plus the other social platforms - the Highlights, made shorter and visual. Use `/cross-post` on the release notes, and the cards of `communication/deliverables/4-isf-effects/` for the visuals.
- **A blog post only for a major version** - one whose new main feature users should hear about in depth. The blog keeps to important news and deep dives on what we are building, so a patch, or a version whose Highlights fit in a story, gets none. Ask the user.
- Add the main new features to the website's highlights, if they deserve it.
- Answer the GitHub issues and Discord threads the release fixes, and close them.
