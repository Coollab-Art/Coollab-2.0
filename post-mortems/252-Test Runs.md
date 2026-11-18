# Test Runs

*2026 November 18*

Most of a session's time went to cargo, not to thinking: over the two days implementing steps 3 and 4a of the slots plan, about 9 of 13 active hours were builds (4.0 h), unit-test runs (2.8 h), the snapshot suite (1.0 h) and clippy (1.0 h). Locally, a change now runs only the few tests it has a reason to move: the unit tests of the crates it touched, and the 2-3 snapshot tests exercising the path it changed (one of each kind when it changed machinery every test goes through). The full suites are CI's, which runs once per plan, dispatched at its last recap, and for a release. The weekly scheduled run and its skip-if-quiet check are gone (`test.yml`).

## Alternatives considered

**Full suites locally at the end of a plan, vs only in CI.** A full local snapshot run took 7-16 minutes on this machine, and the full unit run up to 45; CI runs both on three OSes anyway. The cost is that a regression outside the picked tests surfaces only at the plan's end, so the pick has to follow the path the change touched rather than the first related names.

**CI on every push.** Rejected for the quota: the repo is private, macOS minutes count 10x and Windows 2x, and a full 3-OS run costs about 400-500 of the plan's 3,000 monthly quota-minutes.

**Keep the weekly run, or make it Linux-only (about 120 quota-minutes a month), as a safety net for work outside a plan.** The user mostly works in plans, so whatever lands between two plans is caught by the next plan's run. Four weekly 3-OS runs took more than half the monthly quota, and the run had been red for four weeks without anyone noticing: GitHub mails a scheduled run's failure only to whoever last edited its schedule.

**Picking a few unit tests inside a crate, like the snapshot tests.** Not worth it: a crate's unit tests run in well under a second once compiled, and compiling and linking its test binary costs the same whatever the filter. What a change saves is the number of crates it tests. The exception is slow tests (the editor's, each driving a whole editor; GPU tests), filtered by name.
