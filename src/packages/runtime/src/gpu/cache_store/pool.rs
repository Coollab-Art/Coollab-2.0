use super::open_frame::{FrameReleases, OPEN_FRAMES};
use super::{CacheStore, MemoryBytes, Pool};
use crate::gpu::wgpu_context::OutOfGpuMemory;
use crate::prelude::*;
use derivative::Derivative;
use std::hash::Hash;
use std::sync::{Mutex, Weak};
use tracing::debug;
use utils::lock;

/// What a texture is allocated for; the free list matches it exactly.
///
/// **Mipmap contract**: Any texture with `mip_level_count > 1` MUST have its mipmaps regenerated
/// after every write: whatever writes one calls `generate_mipmaps()` (grep it for the current
/// write paths). See `24-Mipmap Generation and LOD Bias.md`.
// TODO(GPU) Consider a typestate pattern where `acquire_texture()` returns a `DirtyTexture` that must be converted to `PooledTexture` via `generate_mipmaps()`, making it a compile-time error to forget mipmap generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureSpec {
    pub size: ImageSize,
    pub format: wgpu::TextureFormat,
    pub usage: wgpu::TextureUsages,
    pub mip_level_count: u32,
}

/// What a buffer is allocated for; the free list matches it exactly, so
/// its size comes from [`padded_buffer_size`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BufferSpec {
    pub size: wgpu::BufferAddress,
    pub usage: wgpu::BufferUsages,
}

/// The size of a buffer holding `byte_count` bytes: a power of two, so
/// contents of varying length (text geometry) share a few buckets of the
/// free list, and at least one 4-byte word, since a copy moves whole words
/// and wgpu panics on a zero-sized slice.
pub fn padded_buffer_size(byte_count: usize) -> wgpu::BufferAddress {
    (byte_count as wgpu::BufferAddress)
        .max(wgpu::COPY_BUFFER_ALIGNMENT)
        .next_power_of_two()
}

impl CacheStore {
    /// A texture of `spec`, from the free list or new. Its contents are
    /// whatever its last user left: treat them as garbage.
    pub fn acquire_texture(&self, gpu: &GpuDevice, spec: &TextureSpec) -> Result<PooledTexture> {
        let (free, generation) = self.take_free::<wgpu::Texture>(spec);
        let texture = match free {
            Some(texture) => texture,
            None => self.allocate_counted(gpu, texture_bytes(spec), "create a texture", || {
                debug!(
                    "Creating a texture ({}x{}, {:?})",
                    spec.size.width(),
                    spec.size.height(),
                    spec.format
                );
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("PooledTexture"),
                    size: wgpu::Extent3d {
                        width: spec.size.width(),
                        height: spec.size.height(),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: spec.mip_level_count,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: spec.format,
                    usage: spec.usage,
                    view_formats: &[],
                })
            })?,
        };
        Ok(PooledTexture(Arc::new(
            self.lend(texture, *spec, generation),
        )))
    }

    /// A buffer of `spec`, from the free list or new. Its contents are
    /// whatever its last user left. Unlabelled: a pooled buffer serves one
    /// op after another.
    pub fn acquire_buffer(&self, gpu: &GpuDevice, spec: &BufferSpec) -> Result<PooledBuffer> {
        let (free, generation) = self.take_free::<wgpu::Buffer>(spec);
        let buffer = match free {
            Some(buffer) => buffer,
            None => self.allocate_counted(gpu, spec.size, "create a buffer", || {
                gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("PooledBuffer"),
                    size: spec.size,
                    usage: spec.usage,
                    mapped_at_creation: false,
                })
            })?,
        };
        Ok(PooledBuffer(Arc::new(self.lend(buffer, *spec, generation))))
    }

    /// Counts `bytes` against the budget for what `allocate` makes. Out of
    /// GPU memory, it trims to nothing and tries once more.
    fn allocate_counted<Allocation>(
        &self,
        gpu: &GpuDevice,
        bytes: u64,
        what_failed: &str,
        allocate: impl Fn() -> Allocation,
    ) -> Result<Allocation> {
        let allocation = match gpu.catch_errors(what_failed, &allocate) {
            Err(error) if error.find::<OutOfGpuMemory>().is_some() => {
                self.trim(MemoryBytes::ZERO);
                gpu.catch_errors(what_failed, &allocate)?
            }
            result => result?,
        };
        lock(&self.pool).allocated_bytes += bytes;
        Ok(allocation)
    }

    /// A free allocation of `spec`: first one this thread's open frame
    /// released (reusing it within the frame that last used it is ordered
    /// by the frame's encoder), then one of the pool's.
    fn take_free<Allocation: PooledAllocation>(
        &self,
        spec: &Allocation::Spec,
    ) -> (Option<Allocation>, u64) {
        let mut pool = lock(&self.pool);
        let generation = pool.generation;
        let released_by_this_frame = OPEN_FRAMES
            .try_with(|frames| {
                let mut frames = frames.borrow_mut();
                let list = Allocation::released_in(frames.last_mut()?);
                let position = list.iter().position(|lent| {
                    lent.spec == *spec
                        && lent.generation == generation
                        && std::ptr::eq(lent.pool.as_ptr(), Arc::as_ptr(&self.pool))
                })?;
                Some(list.swap_remove(position).allocation)
            })
            .ok()
            .flatten();
        let free = released_by_this_frame.or_else(|| {
            Allocation::free_list(&mut pool, *spec)
                .pop()
                .map(|(allocation, _)| allocation)
        });
        (free, generation)
    }

    fn lend<Allocation: PooledAllocation>(
        &self,
        allocation: Allocation,
        spec: Allocation::Spec,
        generation: u64,
    ) -> Pooled<Allocation> {
        Pooled(Lent {
            allocation,
            spec,
            generation,
            pool: Arc::downgrade(&self.pool),
        })
    }
}

/// What a texture of `spec` takes on the GPU, every mip level included: an
/// estimate, which the driver's padding and alignment exceed a little.
pub(crate) fn texture_bytes(spec: &TextureSpec) -> u64 {
    // A depth-stencil format has no single block size: 4 bytes a texel at
    // most, except `Depth32FloatStencil8` (8), which this underestimates.
    let bytes_per_texel = u64::from(spec.format.block_copy_size(None).unwrap_or(4));
    (0..spec.mip_level_count)
        .map(|level| {
            let width = u64::from((spec.size.width() >> level).max(1));
            let height = u64::from((spec.size.height() >> level).max(1));
            width * height * bytes_per_texel
        })
        .sum()
}

/// An allocation lent by the [`CacheStore`]: back on its free list when the
/// last clone drops. Holding a clone is what keeps it out of reuse - the
/// lease any holder outside the executor needs (the preview's image, a
/// frame-history ring, a readback in flight).
#[derive(Debug)]
struct Pooled<Allocation: PooledAllocation>(Lent<Allocation>);

/// A lent allocation, with what it returns to.
#[derive(Derivative)]
#[derivative(Debug)]
pub(super) struct Lent<Allocation: PooledAllocation> {
    allocation: Allocation,
    spec: Allocation::Spec,
    /// The pool's generation when it was lent.
    generation: u64,
    #[derivative(Debug = "ignore")]
    pool: Weak<Mutex<Pool>>,
}

impl<Allocation: PooledAllocation> Lent<Allocation> {
    pub(super) fn return_to_free_list(self) {
        // Pool gone, or cleared since: the allocation is simply dropped.
        let Some(pool) = self.pool.upgrade() else {
            return;
        };
        let mut pool = lock(&pool);
        if pool.generation != self.generation {
            return;
        }
        let released = pool.current_pull;
        Allocation::free_list(&mut pool, self.spec).push((self.allocation, released));
    }
}

pub(super) trait PooledAllocation: Clone + std::fmt::Debug {
    type Spec: Copy + std::fmt::Debug + Hash + Eq;
    fn free_list(pool: &mut Pool, spec: Self::Spec) -> &mut Vec<(Self, PullId)>;
    fn released_in(frame: &mut FrameReleases) -> &mut Vec<Lent<Self>>;
}

impl PooledAllocation for wgpu::Texture {
    type Spec = TextureSpec;
    fn free_list(pool: &mut Pool, spec: TextureSpec) -> &mut Vec<(Self, PullId)> {
        pool.free_textures.entry(spec).or_default()
    }
    fn released_in(frame: &mut FrameReleases) -> &mut Vec<Lent<Self>> {
        &mut frame.textures
    }
}

impl PooledAllocation for wgpu::Buffer {
    type Spec = BufferSpec;
    fn free_list(pool: &mut Pool, spec: BufferSpec) -> &mut Vec<(Self, PullId)> {
        pool.free_buffers.entry(spec).or_default()
    }
    fn released_in(frame: &mut FrameReleases) -> &mut Vec<Lent<Self>> {
        &mut frame.buffers
    }
}

impl<Allocation: PooledAllocation> Drop for Pooled<Allocation> {
    fn drop(&mut self) {
        let mut lent = Some(Lent {
            allocation: self.0.allocation.clone(),
            spec: self.0.spec,
            generation: self.0.generation,
            pool: self.0.pool.clone(),
        });
        // Held by this thread's open frame, which may have recorded a
        // command using it; returned at once when no frame is open, or when
        // the thread is shutting down.
        let _ = OPEN_FRAMES.try_with(|frames| {
            if let Some(frame) = frames.borrow_mut().last_mut()
                && let Some(lent) = lent.take()
            {
                Allocation::released_in(frame).push(lent);
            }
        });
        if let Some(lent) = lent {
            lent.return_to_free_list();
        }
    }
}

/// A texture lent by the [`CacheStore`]. Cheap to clone.
#[derive(Clone, Debug)]
pub struct PooledTexture(Arc<Pooled<wgpu::Texture>>);

impl PooledTexture {
    /// No other `PooledTexture` holds it. A `wgpu::Texture` cloned through
    /// `Deref`, or a view, is not counted.
    pub fn is_uniquely_held(&self) -> bool {
        // Sound although pulls run on several threads, each with its own
        // frame encoder, and the pool's open frames only protect a texture's
        // last drop: a texture shared across simulations is also held by this
        // simulation's working set or by the store, which keeps its count
        // above 1.
        Arc::strong_count(&self.0) == 1
    }

    pub fn spec(&self) -> TextureSpec {
        self.0.0.spec
    }
}

impl std::ops::Deref for PooledTexture {
    type Target = wgpu::Texture;
    fn deref(&self) -> &wgpu::Texture {
        &self.0.0.allocation
    }
}

/// A buffer lent by the [`CacheStore`]. Cheap to clone.
#[derive(Clone, Debug)]
pub struct PooledBuffer(Arc<Pooled<wgpu::Buffer>>);

impl PooledBuffer {
    /// No other `PooledBuffer` holds it, as `PooledTexture::is_uniquely_held`.
    pub fn is_uniquely_held(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }
}

impl std::ops::Deref for PooledBuffer {
    type Target = wgpu::Buffer;
    fn deref(&self) -> &wgpu::Buffer {
        &self.0.0.allocation
    }
}
