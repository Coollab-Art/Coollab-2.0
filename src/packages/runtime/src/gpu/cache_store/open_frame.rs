use super::pool::{Lent, TextureAllocation};
use std::cell::RefCell;
use std::marker::PhantomData;

thread_local! {
    /// What each frame open on this thread released, innermost last.
    pub(super) static OPEN_FRAMES: RefCell<Vec<FrameReleases>> = const { RefCell::new(Vec::new()) };
}

/// The allocations a frame released.
#[derive(Default)]
pub(super) struct FrameReleases {
    pub(super) textures: Vec<Lent<TextureAllocation>>,
    pub(super) buffers: Vec<Lent<wgpu::Buffer>>,
}

impl FrameReleases {
    fn return_to_free_lists(self) {
        self.textures
            .into_iter()
            .for_each(Lent::return_to_free_list);
        self.buffers.into_iter().for_each(Lent::return_to_free_list);
    }
}

/// A frame open on this thread: an allocation released while it is open
/// stays out of the shared free lists until the frame is submitted. A
/// command the frame recorded may still read it, and another thread's frame
/// writing it, submitted first, would run before that read: the queue only
/// orders submits. The frame itself reuses it at once, since its encoder
/// orders its own commands. Not `Send`: the releases it holds are this
/// thread's.
pub(crate) struct OpenFrame {
    /// Its place among the frames open on this thread.
    depth: usize,
    not_send: PhantomData<*const ()>,
}

impl OpenFrame {
    pub fn begin() -> Self {
        let depth = OPEN_FRAMES.with_borrow_mut(|frames| {
            frames.push(FrameReleases::default());
            frames.len() - 1
        });
        Self {
            depth,
            not_send: PhantomData,
        }
    }

    /// What the frame released goes to other threads, through the frame it
    /// is nested in if any, whose own commands may still read it: once the
    /// frame is submitted, or dropped unsubmitted.
    pub fn hand_over_releases(&self) {
        let released = OPEN_FRAMES
            .try_with(|frames| {
                let mut frames = frames.borrow_mut();
                let released = std::mem::take(frames.get_mut(self.depth)?);
                match self
                    .depth
                    .checked_sub(1)
                    .and_then(|outer| frames.get_mut(outer))
                {
                    Some(outer) => {
                        outer.textures.extend(released.textures);
                        outer.buffers.extend(released.buffers);
                        None
                    }
                    None => Some(released),
                }
            })
            .ok()
            .flatten();
        // Outside the borrow: a return locks the pool.
        if let Some(released) = released {
            released.return_to_free_lists();
        }
    }
}

impl Drop for OpenFrame {
    /// What was recorded and not submitted never runs, so what the frame
    /// released is free either way.
    fn drop(&mut self) {
        self.hand_over_releases();
        let _ = OPEN_FRAMES.try_with(|frames| {
            let mut frames = frames.borrow_mut();
            debug_assert_eq!(frames.len(), self.depth + 1, "frames close innermost first");
            frames.truncate(self.depth);
        });
    }
}

/// While it lives, allocations released on this thread go straight to the
/// shared free lists: for dropping what no recorded command reads.
pub(super) struct SuspendedFrames(Vec<FrameReleases>);

impl SuspendedFrames {
    pub(super) fn begin() -> Self {
        Self(
            OPEN_FRAMES
                .try_with(|frames| std::mem::take(&mut *frames.borrow_mut()))
                .unwrap_or_default(),
        )
    }
}

impl Drop for SuspendedFrames {
    fn drop(&mut self) {
        let suspended = std::mem::take(&mut self.0);
        let _ = OPEN_FRAMES.try_with(|frames| *frames.borrow_mut() = suspended);
    }
}
