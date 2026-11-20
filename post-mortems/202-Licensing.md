# Licensing

*2026 October 9*

*Status: implemented.*

The repo had no license at all. The metainfo for Linux packages needs one, and so does anything published. The business model shaped the choice: each update goes to patrons a month before it is distributed publicly and its code is pushed to the public repo. The apps (`src/apps/*`) and `compiler-frontend` are now GPL-3.0-or-later, every other crate is BSL-1.0, and every crate is `publish = false` until it is actually released. `LICENSE` at the root has the split. *(The `tests` app joined the GPL side in `268-Coollab-Format Snapshot Tests.md`, so it can snapshot Coollab's own formats.)*

## Alternatives considered

**GPL for the apps, permissive for the libraries, vs. GPL everywhere.** v1 was GPL3 because Blender is. GPL everywhere protects most against closed forks, but `compiler`, `runtime` and the other packages are meant to be reused by other applications (MapGyver, even closed-source ones), and a GPL library rules that out. A third option was a restricted early-access license for patron builds, then GPL for the same code a month later. That would make the patron delay enforceable, where under GPL a patron may legally share a build and its source. It was rejected: it needs paperwork, and it only works while one person holds all the copyright. Under GPL the delay is an honor system, as it is today.

**`compiler-frontend` stays GPL with the apps.** By design it is the Coollab-specific layer: the node library, and the translation of what the user authored into a `DataGraph` ("anything an app other than Coollab would want belongs in `compiler`"). If it were permissive, a closed app could reuse nearly all of Coollab and rewrite only the UI.

**BSL-1.0 for the libraries, vs. MIT OR Apache-2.0.** I leaned slightly towards MIT OR Apache-2.0: it is the Rust ecosystem's default, every corporate allowlist includes it, and Apache adds a patent grant. The user preferred Boost, which they already use for their libraries (`egui-noodle` included), because users don't have to credit the library in their binaries. The patent grant matters to companies with patent portfolios, and little for these crates.

**GPL-3.0-or-later, vs. -only.** "Or later" keeps Coollab compatible with code under a future GPL version, at the price of trusting what the FSF puts in it. GIMP is GPL-3.0-or-later and Blender GPL-2.0-or-later.

**No CLA.** Three other people have committed (Killian Guilland, Guillaume Tritsch, Marex-coder), and as interns they most likely own the copyright on their code. A CLA would keep the option of relicensing the GPL apps or selling commercial licenses of them. The user doesn't want those options. For the BSL libraries a CLA adds almost nothing, since Boost already allows any reuse. The contributors' implied agreement is considered enough. A written "yes" from each was recommended as cheap insurance, but not made blocking. `CONTRIBUTING.md` makes the rule explicit from now on: a contribution takes the license of the folder it lands in.

**Every crate `publish = false`.** Cargo publishes by default. With the line, releasing a crate to crates.io is a deliberate decision made per crate: the crate loses the line on the day it is released.
