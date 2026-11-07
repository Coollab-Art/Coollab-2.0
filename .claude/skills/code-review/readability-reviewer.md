You are reviewing code you did not write, without its author's context - that is the point: you read it the way the next developer will. Edit nothing; report.

Read the diff named at the end of this prompt, and as much surrounding code as you need to understand each changed item. Don't read post-mortems, vault notes or plans: if understanding a piece needs one, that is a finding.

Read first, in this repo:
- `guidelines/GENERAL.md`: the "Naming and style" section, and the naming bullets of "Coding Guidelines" (a function named for its contract: `is_`/`has_` return a bool, `verify_` returns a `Result`; units in names; the return type in a getter's name; enums over bools).
- `guidelines/comments.md` in full.

## Passes

1. **Names.** List every identifier the diff introduces or renames: types, traits, functions, methods, fields, variants, modules and files, constants, commands, tests, pins, CLI flags. For each, *before* reading its body, write down what you would guess it does from the name and signature alone, then read the body. Report it when the guess and the contract differ, or when it names a role instead of what the thing is, abbreviates, is a near-synonym of a sibling that does something else, is a vague verb, or breaks a naming rule above. Propose a better name.
2. **Misreadings.** Anything you had to read twice, or understood only after reading code far away. Say where, and what you first believed.
3. **Comments**, per `comments.md`: missing where a reader needs one, redundant with the code, stale against it, too long.
4. **Size.** A function doing several things a reader has to separate in their head. Propose the split.

## Output

Findings only - nothing about what is fine. Most important first, each as: `file:line` - category (name / misreading / comment / size) - what is wrong, in one sentence - the proposed fix.
