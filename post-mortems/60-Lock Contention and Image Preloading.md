# Lock Contention and Image Preloading

*2026 April 7*

The UI was freezing when switching scenes in the Switcher, and also when adding scenes with slow-to-compile shaders. Two related root causes.

## Problem 1: Images reloaded from disk on every scene switch

`RtnLoadImage` didn't cache its `ImageData` - every `execute()` went through `ImageLibrary::get_from_file()`. Since the Switcher only executes the active subgraph, inactive scenes' images could get evicted from the ImageLibrary (after 10s, ref_count==1), requiring a full reload from disk on the next switch.

### Alternatives Considered

| Option                                                           | Pros                                                                         | Cons                                                                                                                             | Verdict              |
| ---------------------------------------------------------------- | ---------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------- | -------------------- |
| **Cache in node + preload at graph creation** (chosen)           | Images loaded once, node's reference prevents eviction, switching is instant | Slightly more memory (inactive scenes hold image references)                                                                     | Chosen               |
| **Async image loading** (return placeholder, load in background) | No locking changes needed, future-proof                                      | Images "pop in" with delay, more complex, changes user-visible behavior (would be especially problematic when exporting a video) | Rejected             |
| **Clone Blackboard to reduce lock hold time**                    | Reduces contention symptom                                                   | Doesn't fix the root cause (unnecessary reloads), user asked "what if render() modifies blackboard in the future?"               | Not sufficient alone |

### Implementation

~~Added `preload()` method to the `RuntimeNode` trait (default no-op). `RtnLoadImage` caches its `ImageData` after first load and implements `preload()` to load eagerly. `RtnSwitcher` delegates `preload()` to ALL subgraphs. `Runtime::set_runtime_graph()` calls `preload()` after graph creation. (`preload()` later took a `PreloadContext` instead of a bare `&mut ImageLibrary`, so nodes resolve their input pins - including variable-driven paths - at preload time; see `90-LoadImage Path Pin and Preload Context.md`.)~~

Superseded by `148-Load Image Split.md`: both halves of this mechanism are gone. The per-op cache is redundant now that the executor skips a pure op whose version matches its `op_caches` entry (`98-Pure Operations and Derived Versioning.md`), and `preload` itself was a degraded copy of the executor's loop - it could not resolve an upstream op's output, compute a version, or touch GPU state. The replacement is one real `execute` with side effects suppressed at graph-set time, which also warms pipeline compilation (Problem 1's diagnosis - that a scene switch re-does work - stands; only the mechanism changed). The eviction the problem describes is also moot: the path-keyed image library is deleted.

## Problem 2: Render threads held Blackboard lock too long

Both render threads (preview + output window) held the Blackboard lock for the entire frame: disk I/O + GPU work + vsync wait. This blocked all UI code that needed the Blackboard. The MIDI polling loop (every 5ms) made it worse by using a blocking `lock()` inside an async context, freezing the entire Dioxus tokio runtime.

### Alternatives Considered

| Option                                                 | Pros                                                                      | Cons                                                                                 | Verdict              |
| ------------------------------------------------------ | ------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | -------------------- |
| **Clone Blackboard snapshot in render loops** (chosen) | Blackboard held only for microseconds (clone), UI never blocked by render | One frame of lag for variable changes (acceptable), render can't write to Blackboard | Chosen               |
| **Convert all UI locks to try_lock**                   | Quick fix                                                                 | Whack-a-mole, some UI operations need to actually write, doesn't fix the root cause  | Not sufficient alone |
| **RwLock instead of Mutex**                            | Multiple readers can coexist                                              | UI needs write access (scene switching), still blocks on read lock during render     | Rejected             |

### Lock ordering invariant

After the refactor, the invariant is: **never hold Blackboard while blocking on Runtime.** The render threads briefly hold both (Runtime first, then Blackboard for `update_variables`). No code path holds Blackboard while blocking on Runtime. This is 100% deadlock-free (verified by exhaustive analysis of all lock acquisition sites).

Also: in async contexts (Dioxus `use_future`), always use `try_lock()` for Blackboard to avoid blocking the tokio runtime.

### apply_to_runtime

`apply_to_runtime()` was also holding both locks during the slow `set_runtime_graph()` call. Fixed by releasing Blackboard before acquiring Runtime (the variable registration is fast, the graph compilation is slow).
