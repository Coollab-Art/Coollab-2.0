# Tasks - Rules and Gotchas

On-demand deep-dive for the `tasks` package and everything that runs through it. Read before writing anything that completes later - a compile off the UI thread, an export, a thumbnail, a file picker, a periodic save. Part of the guidelines set; `GENERAL.md` holds the always-on rules. Why it is shaped this way: `192-Task System.md`.

## The rule: anything that completes later is a task

- **No hand-rolled future polled by a widget, no ad-hoc thread, no private channel.** It is a type implementing `tasks::Task`, spawned on `Tasks`, and its result is read by the frame loop with `TaskHandle::try_output` or awaited by another task. Two things stay outside: streaming services (the live render loop, video decode, audio, NDI - a deadline every frame, their own threads) and the HTTP/MCP server's tokio thread, which tasks never run on.
- **One type per task, like a command.** Its arguments are its fields, its `Debug` is what the monitor shows (implement it by hand when the derived one would print a whole graph), and every policy method is required: `family`, `lane`, `deadline`, `on_handle_drop`, `visibility`, `in_perform`, `on_app_quit`, `key`. Write `run` as an `async fn`.
- **Pick the family with the decision procedure on `Family`**, in order, first "yes" wins: blocked on it right now -> `Awaited`; the user or an agent asked for it -> `Requested`; changes what is on screen -> `Visible`; else `Background`. Each question is about the *instance*, so re-declare when the answer changes (a thumbnail scrolling into view). Never pick by how important the work *feels*.
- **Keep the body short, do the work in slices.** `task.cpu(..)` / `task.blocking(..)` for sync chunks, `task.gpu(|runtime| ..)` for one GPU slice, `task.main(..)` to apply something on the UI thread. Slices start at once and return handles, so a pipeline keeps several in flight and awaits them when it needs them. A body on `Lane::Cpu` may run one sync chunk directly, as the preview's compile does.
- **Long sync chunks check `task.checkpoint()?`.** Cancellation only reaches a task at an `.await`.
- **Change-driven work is a `Trigger`, not a loop that polls.** Whatever changes arms it; `Coalesce { settle, min_interval, max_delay }` says when the task runs. Settling debounces, the interval rate-limits, and `max_delay` is both the cap and the deadline.
- **A task's error is a `utils::Error`** - `Send + Sync` since this work - and cancellation is `tasks::is_cancelled(&error)`, never a message match. `utils::is_internal` looks through the `source` chain, so an error shared between several awaiters keeps its classification.

## Gotchas

- **A lane's resource exists only while that lane is polled.** `task.gpu(|runtime: &mut Runtime| ..)` is handed the `&mut` the editor passed to `Tasks::poll(Lane::Gpu, &mut self.runtime, ..)`, downcast from `&mut dyn Any`, for the duration of that one closure. Asking for a type the lane is not polled with is an internal error, and a task cannot hold the GPU across an `.await` - which is the point of slicing.
- **Dropping a handle may cancel the task.** `HandleDrop::Cancel` tasks die with their handle; call `detach()` to keep one running after the handle goes (the `tasks.start_dummy` command does). A handle from a `KeyPolicy::Dedup` spawn never cancels on drop - the task was somebody else's first.
- **A keyed `Dedup` task's output must be the same type for every spawner**, or the second spawn fails with an internal error: the key is what says "the same work".
- **Finished slices are not kept in the registry's history**, only finished tasks are, so `tasks.list` after a 60-slice task shows the task, not 60 rows.
- **Test the scheduler without threads**: `Tasks::with_clock(Config { cpu_workers: 0, blocking_workers: 0 }, clock)` starts no workers, and the test polls lanes by hand (`tasks.poll(Lane::Cpu, &mut (), Budget::All)`) and moves the clock. Real threads and sleeps are flaky by construction. The command tests' `Editor` builds its `Tasks` this way too.
- **`Tasks::new` on wasm starts no workers**: the app must poll the Cpu and Blocking lanes from its main thread as well. The package builds for the browser and is in `check_browser_build.py`.
