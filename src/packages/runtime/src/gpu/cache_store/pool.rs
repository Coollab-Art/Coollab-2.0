use super::open_frame::{FrameReleases, OPEN_FRAMES};
use super::{CacheStore, Generation, MemoryBytes, Pool};
use crate::gpu::mipmap_pipeline::MipmapPipeline;
use crate::gpu::wgpu_context::OutOfGpuMemory;
use crate::prelude::*;
use derivative::Derivative;
use std::collections::VecDeque;
use std::hash::Hash;
use std::sync::{Mutex, Weak};
use std::time::Duration;
use tracing::debug;
use utils::{format_file_size, lock};

/// What a texture is allocated for; the free list matches it exactly. Only
/// a mipmapped image's texture has more than one level, and nothing writes
/// it after (`240-Mipmaps Where Read.md`).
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
        Ok(PooledTexture(self.acquire(gpu, spec)?))
    }

    /// A buffer of `spec`, from the free list or new. Its contents are
    /// whatever its last user left.
    pub fn acquire_buffer(&self, gpu: &GpuDevice, spec: &BufferSpec) -> Result<PooledBuffer> {
        Ok(PooledBuffer(self.acquire(gpu, spec)?))
    }

    fn acquire<Allocation: PooledAllocation>(
        &self,
        gpu: &GpuDevice,
        spec: &Allocation::Spec,
    ) -> Result<Arc<Pooled<Allocation>>> {
        let (free, generation) = self.take_free::<Allocation>(spec);
        let allocation = match free {
            Some(allocation) => allocation,
            None => self.allocate_counted(gpu, spec, generation)?,
        };
        Ok(Arc::new(self.lend(allocation, *spec, generation)))
    }

    /// A buffer of its own, neither pooled nor counted, for what dies with
    /// the frame it is recorded in (an upload too big for the staging
    /// belt). Out of GPU memory, it trims to nothing and tries once more.
    #[expect(
        clippy::disallowed_methods,
        reason = "a transient buffer, scoped like the store's allocations"
    )]
    pub(crate) fn create_transient_buffer(
        &self,
        gpu: &GpuDevice,
        descriptor: &wgpu::BufferDescriptor,
    ) -> Result<wgpu::Buffer> {
        verify_buffer_fits(gpu, descriptor.size)?;
        self.create_or_trim_and_retry(gpu, "create a buffer", || {
            gpu.device.create_buffer(descriptor)
        })
    }

    /// A new allocation of `spec`, counted in what the allocations take
    /// unless the store was cleared since `generation`: it then belongs to
    /// no generation it counts. Out of GPU memory, it trims to nothing and
    /// tries once more.
    pub(super) fn allocate_counted<Allocation: PooledAllocation>(
        &self,
        gpu: &GpuDevice,
        spec: &Allocation::Spec,
        generation: Generation,
    ) -> Result<Allocation> {
        Allocation::verify_fits(gpu, spec)?;
        let allocation = self.create_or_trim_and_retry(gpu, Allocation::WHAT_FAILED, || {
            Allocation::create(gpu, spec)
        })?;
        let mut pool = lock(&self.pool);
        if pool.generation == generation {
            pool.allocated_bytes += Allocation::bytes(spec);
        }
        Ok(allocation)
    }

    fn create_or_trim_and_retry<Allocation>(
        &self,
        gpu: &GpuDevice,
        what_failed: &str,
        create: impl Fn() -> Allocation,
    ) -> Result<Allocation> {
        match gpu.catch_errors(what_failed, &create) {
            Err(error) if error.find::<OutOfGpuMemory>().is_some() => {
                self.trim(MemoryBytes::ZERO);
                gpu.catch_errors(what_failed, &create)
            }
            result => result,
        }
    }

    /// A free allocation of `spec`: first one this thread's open frame
    /// released (reusing it within the frame that last used it is ordered
    /// by the frame's encoder), then the pool's most recently released.
    /// Also the generation a new allocation is lent in.
    pub(super) fn take_free<Allocation: PooledAllocation>(
        &self,
        spec: &Allocation::Spec,
    ) -> (Option<Allocation>, Generation) {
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
            let lists = Allocation::free_lists(&mut pool);
            let list = lists.get_mut(spec)?;
            let (allocation, _) = list.pop_back()?;
            if list.is_empty() {
                lists.remove(spec);
            }
            Some(allocation)
        });
        (free, generation)
    }

    fn lend<Allocation: PooledAllocation>(
        &self,
        allocation: Allocation,
        spec: Allocation::Spec,
        generation: Generation,
    ) -> Pooled<Allocation> {
        Pooled(Some(Lent {
            allocation,
            spec,
            generation,
            pool: Arc::downgrade(&self.pool),
        }))
    }
}

/// What a texture of `spec` takes on the GPU, every mip level included: an
/// estimate, which the driver's padding and alignment exceed a little.
pub(crate) fn texture_bytes(spec: &TextureSpec) -> u64 {
    let format = spec.format;
    let extent = wgpu::Extent3d {
        width: spec.size.width(),
        height: spec.size.height(),
        depth_or_array_layers: 1,
    };
    (0..spec.mip_level_count)
        .map(|level| {
            let level_extent = extent.mip_level_size(level, wgpu::TextureDimension::D2);
            // wgpu's footprint is `unimplemented!` for a format with no block
            // size other than a depth-stencil one (the multi-planar video
            // formats, never pooled): 4 bytes a texel then.
            if format.block_copy_size(None).is_some() || format.is_depth_stencil_format() {
                format.theoretical_memory_footprint(level_extent)
            } else {
                u64::from(level_extent.width) * u64::from(level_extent.height) * 4
            }
        })
        .sum()
}

/// An allocation lent by the [`CacheStore`]: holding a clone keeps it out of
/// reuse, and the last clone dropped returns it to its free list.
#[derive(Debug)]
struct Pooled<Allocation: PooledAllocation>(Option<Lent<Allocation>>);

impl<Allocation: PooledAllocation> Pooled<Allocation> {
    #[expect(clippy::expect_used, reason = "only `drop` takes it out")]
    fn lent(&self) -> &Lent<Allocation> {
        self.0
            .as_ref()
            .expect("a pooled allocation is lent until dropped")
    }
}

/// Whether a handle on a pooled allocation is its only one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holding {
    Alone,
    Shared,
}

/// A handle on an allocation the [`CacheStore`] lends: what a resource taken
/// to be written or reused holds ([`Taken`]).
pub trait PooledHandle {
    /// `Alone` when no other handle of its kind holds its allocation. An
    /// allocation cloned through `Deref`, or a texture's view, is not
    /// counted.
    fn holding(&self) -> Holding;
}

/// How the op that took a resource holds the allocation handed over to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handover {
    /// Its own input, held by nothing else: writing it, or reusing its
    /// memory, spares a copy.
    Alone,
    /// Made for it, in the format it asked for: it may write it, but
    /// writing it spares no copy.
    Fresh,
    /// Another handle holds it too: it only reads it.
    Shared,
}

/// An allocation handed over to the op that took the resource holding it,
/// with how it holds it, which `FrameContext::reuse_or` decides on. Only a
/// resource given up makes one (`BufferData::into_gpu_buffer`,
/// `ImageData::into_gpu_texture`).
#[derive(Debug)]
pub struct Taken<Handle> {
    handle: Handle,
    handover: Handover,
}

impl<Handle: PooledHandle> Taken<Handle> {
    /// `handle`, the taker's own input: `Alone` when no other handle holds
    /// it. Made after the resource it came from is consumed, so that
    /// resource's own handle does not count as a second holder.
    pub(crate) fn handed_over(handle: Handle) -> Self {
        let handover = match handle.holding() {
            Holding::Alone => Handover::Alone,
            Holding::Shared => Handover::Shared,
        };
        Self { handle, handover }
    }

    /// `handle`, made for the taker.
    pub(crate) fn fresh(handle: Handle) -> Self {
        Self {
            handle,
            handover: Handover::Fresh,
        }
    }

    /// Shared unless the allocation `fits` the taker's write: one it holds
    /// alone but cannot write as it asks (a texture with a mip chain, whose
    /// levels the write would leave stale), it only reads.
    pub(crate) fn requiring(self, fits: bool) -> Self {
        if fits {
            return self;
        }
        Self {
            handover: Handover::Shared,
            ..self
        }
    }

    pub fn handover(&self) -> Handover {
        self.handover
    }

    /// The allocation, for a taker that only reads it.
    pub fn into_handle(self) -> Handle {
        self.handle
    }
}

/// `PooledHandle::holding` for every kind of allocation.
fn holding_of<Allocation: PooledAllocation>(pooled: &Arc<Pooled<Allocation>>) -> Holding {
    // Sound although pulls run on several threads, each with its own frame
    // encoder, and the pool's open frames only protect an allocation's last
    // drop: one shared across simulations is also held by this simulation's
    // working set or by the store, which keeps its count above 1.
    if Arc::strong_count(pooled) == 1 {
        Holding::Alone
    } else {
        Holding::Shared
    }
}

/// What dropping this holder of `pooled` returns to the free list: the
/// allocation's bytes when it is the only holder, nothing otherwise.
fn bytes_held_alone<Allocation: PooledAllocation>(pooled: &Arc<Pooled<Allocation>>) -> u64 {
    if holding_of(pooled) == Holding::Alone {
        Allocation::bytes(&pooled.lent().spec)
    } else {
        0
    }
}

/// A lent allocation, with what it returns to.
#[derive(Derivative)]
#[derivative(Debug)]
pub(super) struct Lent<Allocation: PooledAllocation> {
    allocation: Allocation,
    spec: Allocation::Spec,
    /// The pool's generation when it was lent.
    generation: Generation,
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
        let released = pool.since_start;
        Allocation::free_lists(&mut pool)
            .entry(self.spec)
            .or_default()
            .push_back((self.allocation, released));
    }
}

/// The free allocations of one kind, by spec, each list in release order:
/// the oldest released first.
pub(super) type FreeLists<Spec, Allocation> = HashMap<Spec, VecDeque<(Allocation, Duration)>>;

pub(super) trait PooledAllocation: std::fmt::Debug + Sized {
    type Spec: Copy + std::fmt::Debug + Hash + Eq;
    /// What failed, for the error headline, when creating one fails.
    const WHAT_FAILED: &str;
    /// Errs when `spec` is past what the device allocates: a user error,
    /// which wgpu's validation would report as an internal one.
    fn verify_fits(gpu: &GpuDevice, spec: &Self::Spec) -> Result<()>;
    fn create(gpu: &GpuDevice, spec: &Self::Spec) -> Self;
    /// What one of `spec` takes on the GPU.
    fn bytes(spec: &Self::Spec) -> u64;
    fn free_lists(pool: &mut Pool) -> &mut FreeLists<Self::Spec, Self>;
    fn released_in(frame: &mut FrameReleases) -> &mut Vec<Lent<Self>>;
}

/// A pooled texture with the views and the mipmap bind groups every frame
/// asks for, made once: they live as long as the texture, through every
/// time the pool lends it again.
#[derive(Derivative)]
#[derivative(Debug)]
pub(crate) struct TextureAllocation {
    texture: wgpu::Texture,
    #[derivative(Debug = "ignore")]
    whole_view: wgpu::TextureView,
    #[derivative(Debug = "ignore")]
    base_level_view: wgpu::TextureView,
    /// One view per level above 0, level 1 first.
    #[derivative(Debug = "ignore")]
    higher_level_views: Vec<wgpu::TextureView>,
    /// Each level but the last bound to be read into the next one, with the
    /// layout they were made for: the store's mipmap pipelines are made
    /// again when it is cleared.
    #[derivative(Debug = "ignore")]
    mipmap_bind_groups: Mutex<Option<(wgpu::BindGroupLayout, Arc<[wgpu::BindGroup]>)>>,
}

impl PooledAllocation for TextureAllocation {
    type Spec = TextureSpec;
    const WHAT_FAILED: &str = "create a texture";
    fn verify_fits(gpu: &GpuDevice, spec: &TextureSpec) -> Result<()> {
        let max_side = gpu.device.limits().max_texture_dimension_2d;
        if spec.size.width() > max_side || spec.size.height() > max_side {
            return Err(user_error!(
                "an image of {}x{} is larger than this GPU holds ({max_side} pixels a side)",
                spec.size.width(),
                spec.size.height()
            )
            .fix("use a smaller image, or a lower resolution"));
        }
        Ok(())
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "the store's own allocation, scoped and counted"
    )]
    fn create(gpu: &GpuDevice, spec: &TextureSpec) -> Self {
        debug!(
            "Creating a texture ({}x{}, {:?})",
            spec.size.width(),
            spec.size.height(),
            spec.format
        );
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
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
        });
        let level_view = |level| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        Self {
            whole_view: texture.create_view(&Default::default()),
            base_level_view: level_view(0),
            higher_level_views: (1..spec.mip_level_count).map(level_view).collect(),
            texture,
            mipmap_bind_groups: Mutex::new(None),
        }
    }
    fn bytes(spec: &TextureSpec) -> u64 {
        texture_bytes(spec)
    }
    fn free_lists(pool: &mut Pool) -> &mut FreeLists<TextureSpec, Self> {
        &mut pool.free_textures
    }
    fn released_in(frame: &mut FrameReleases) -> &mut Vec<Lent<Self>> {
        &mut frame.textures
    }
}

impl PooledAllocation for wgpu::Buffer {
    type Spec = BufferSpec;
    const WHAT_FAILED: &str = "create a buffer";
    fn verify_fits(gpu: &GpuDevice, spec: &BufferSpec) -> Result<()> {
        verify_buffer_fits(gpu, spec.size)
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "the store's own allocation, scoped and counted"
    )]
    fn create(gpu: &GpuDevice, spec: &BufferSpec) -> Self {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PooledBuffer"),
            size: spec.size,
            usage: spec.usage,
            mapped_at_creation: false,
        })
    }
    fn bytes(spec: &BufferSpec) -> u64 {
        spec.size
    }
    fn free_lists(pool: &mut Pool) -> &mut FreeLists<BufferSpec, Self> {
        &mut pool.free_buffers
    }
    fn released_in(frame: &mut FrameReleases) -> &mut Vec<Lent<Self>> {
        &mut frame.buffers
    }
}

/// Errs when a buffer of `size_in_bytes` is larger than the device allocates.
fn verify_buffer_fits(gpu: &GpuDevice, size_in_bytes: u64) -> Result<()> {
    let limit_in_bytes = gpu.device.limits().max_buffer_size;
    if size_in_bytes > limit_in_bytes {
        return Err(user_error!(
            "a buffer of {} is larger than this GPU allocates ({})",
            format_file_size(size_in_bytes),
            format_file_size(limit_in_bytes)
        )
        .fix("use fewer particles or rows, or a smaller image"));
    }
    Ok(())
}

impl<Allocation: PooledAllocation> Drop for Pooled<Allocation> {
    fn drop(&mut self) {
        let mut lent = self.0.take();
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
pub struct PooledTexture(Arc<Pooled<TextureAllocation>>);

impl PooledHandle for PooledTexture {
    fn holding(&self) -> Holding {
        holding_of(&self.0)
    }
}

impl PooledTexture {
    pub fn spec(&self) -> TextureSpec {
        self.0.lent().spec
    }

    /// What dropping this holder returns to the free list: the texture's
    /// bytes when it is the only holder, nothing otherwise.
    pub(crate) fn bytes_held_alone(&self) -> u64 {
        bytes_held_alone(&self.0)
    }

    /// A view of its whole mip chain: what a sampled binding reads.
    pub fn whole_view(&self) -> &wgpu::TextureView {
        &self.0.lent().allocation.whole_view
    }

    /// A view of its mip 0 alone: what a render attachment or a storage
    /// binding addresses.
    pub fn base_level_view(&self) -> &wgpu::TextureView {
        &self.0.lent().allocation.base_level_view
    }

    /// Each view of a level above 0, level 1 first.
    pub(crate) fn higher_level_views(&self) -> &[wgpu::TextureView] {
        &self.0.lent().allocation.higher_level_views
    }

    /// Whether it has levels above 0: only a mipmapped image's texture does,
    /// with every level down to 1x1.
    pub fn has_mip_chain(&self) -> bool {
        self.mip_level_count() > 1
    }

    /// One bind group per level but the last, reading it into the next,
    /// through `pipeline`; made once per pipeline layout.
    pub(crate) fn mipmap_bind_groups(
        &self,
        device: &wgpu::Device,
        pipeline: &MipmapPipeline,
    ) -> Arc<[wgpu::BindGroup]> {
        let allocation = &self.0.lent().allocation;
        let mut kept = lock(&allocation.mipmap_bind_groups);
        if let Some((layout, bind_groups)) = &*kept
            && layout == pipeline.bind_group_layout()
        {
            return bind_groups.clone();
        }
        let bind_groups: Arc<[_]> = std::iter::once(&allocation.base_level_view)
            .chain(&allocation.higher_level_views)
            .take(allocation.higher_level_views.len())
            .map(|source_view| pipeline.bind_group(device, source_view))
            .collect();
        *kept = Some((pipeline.bind_group_layout().clone(), bind_groups.clone()));
        bind_groups
    }
}

impl std::ops::Deref for PooledTexture {
    type Target = wgpu::Texture;
    fn deref(&self) -> &wgpu::Texture {
        &self.0.lent().allocation.texture
    }
}

/// A buffer lent by the [`CacheStore`]. Cheap to clone.
#[derive(Clone, Debug)]
pub struct PooledBuffer(Arc<Pooled<wgpu::Buffer>>);

impl PooledHandle for PooledBuffer {
    fn holding(&self) -> Holding {
        holding_of(&self.0)
    }
}

impl PooledBuffer {
    /// As `PooledTexture::bytes_held_alone`.
    pub(crate) fn bytes_held_alone(&self) -> u64 {
        bytes_held_alone(&self.0)
    }
}

impl std::ops::Deref for PooledBuffer {
    type Target = wgpu::Buffer;
    fn deref(&self) -> &wgpu::Buffer {
        &self.0.lent().allocation
    }
}
