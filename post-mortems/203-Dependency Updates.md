# Dependency Updates

*2026 October 9*

*Status: implemented.*

Nothing kept the dependencies current: there was no dependabot or renovate, no written procedure, and the couplings were scattered across files. The naga fork has to match crates.io `wgpu`, the FFmpeg major ties to `ffmpeg-the-third`'s build metadata, and assimp is tied to `asset-importer-sys`. The user wanted regular updates that include merging upstream into our forks. They also wanted a changelog per dependency, with an assessment of which new features we could use. The result is the `/update-deps` skill (`.claude/skills/update-deps/SKILL.md`), plus a SessionStart hook (`.claude/hooks/update_deps_reminder.py`) that reminds once the last run is over 30 days old.

## Alternatives considered

**Rebase the fork's patch branches onto the new release, vs. merging upstream into the fork.** The request was "merge latest upstream into them". For wgpu that fails twice:

- The ~~`glsl-in/*` branches~~ patch branches (`glsl-in/*`, and `valid/*` since `304-Naga Pointer Arguments.md`) are kept as one commit each on top of a release tag, ready to be sent upstream as PRs (`42-Naga GLSL Fixes Upstreamed.md`). Merging upstream into them would break that.
- The fork must sit on the same release as the crates.io `wgpu` we build (`guidelines/glsl.md`). Upstream's trunk is not a release.

So the command rebases each branch onto the release tag of the `wgpu` version being taken, and rebuilds `trunk` as that tag plus one merge per branch. assimp follows the same scheme on `upstream/master`, because assimp releases rarely and our current base is already master.

**Manual command plus a reminder hook, vs. a CI cron or a cloud routine.** A monthly GitHub Action that opens an issue listing what is outdated was the first proposal. A scheduled Claude routine that does the research half was the second. The user chose a manual run, with Claude reminding them about once a month. The update itself cannot run anywhere but the dev machine, because it needs the Windows build, the bundled FFmpeg and the fork checkouts to verify anything. A reminder only needs a date. The hook compares `.claude/dependencies-updated-on`, which the command's last step writes, against today. It prints nothing when the last run is recent.

**The report stays in the conversation, vs. a published page or a committed file.** The proposals were a private web page per run with ideas sent to the vault, or a dated markdown file kept as history. The user answered: "you just tell me in chat, we decide and do it immediately, no need to record anything". A feature worth adopting gets adopted in the same session, so there is nothing left over to file.

**Claude rebases and pushes the forks itself.** The user's standing rule is that Claude never commits. The options offered were: Claude prepares the rebase and the user pushes, the user runs all the fork git, or Claude does it all. The user chose the last. The exception covers the `Coollab-Art` fork repos only, always with `--force-with-lease`. In the main repo, the bumped submodule pointer is still left for the user to stage.

**assimp gets a `Coollab-Art/assimp` fork.** Rebasing carried branches and pushing the result needs a repo we can push to, and Killian's is not one. This reverses the call recorded in `153-Assimp Build.md`; the details are there. The other two options offered were to only *check* assimp (report upstream progress and wait for the patch to land), or to leave it out of the workflow.

**The toolchain and `cargo update` share the first build; each major bump gets its own, vs. one build for everything.** *(2026 November 11)* The first run built the lockfile bump (10 min 53 s, since it touches `syn`, `libc`, `serde_json` and the `windows` crates), then three major bumps (1 min 29 s), then the toolchain (a full rebuild again). The user proposed applying every update before a single build. Measured, most of the saving is in pairing the two changes that each rebuild almost everything; the build per major group is incremental, and it is what pinned sysinfo 0.40's `System::new` returning a `Result`, which its changelog never mentioned, on sysinfo. It also keeps each commit a state that built.

**The npm side is out of scope.** `website/` and `src/tests/isf-reference-compare/` were in the first draft. The user dropped them ("i don't really care about the website and that tooling"). The command says so, so that a later edit doesn't add them back.
