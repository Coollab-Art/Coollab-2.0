//! What an image readback and a buffer readback share: a buffer the GPU
//! copied into, mapped for the CPU to read. Awaited as a future, so a task
//! waits without holding a thread; `wait` blocks, for a caller outside any
//! lane. See `63-NDI Output.md`.

use crate::prelude::*;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

/// A copy submitted to the GPU, into `buffer`, not yet readable by the CPU.
pub(crate) struct MappedRead {
    /// At least `len` bytes: a pooled buffer's size rounds up.
    buffer: PooledBuffer,
    device: wgpu::Device,
    /// The bytes read, from the start of `buffer`.
    len: u64,
    /// `None` until the first poll asks for the mapping.
    mapping: Option<Arc<Mutex<Mapping>>>,
    /// A mapping was asked for and the buffer not unmapped since: it must
    /// be, before the pool lends it again.
    is_mapping: bool,
}

/// What the map callback hands the future.
#[derive(Default)]
struct Mapping {
    result: Option<std::result::Result<(), wgpu::BufferAsyncError>>,
    waker: Option<Waker>,
}

impl MappedRead {
    pub(crate) fn new(buffer: PooledBuffer, device: wgpu::Device, len: u64) -> Self {
        Self {
            buffer,
            device,
            len,
            mapping: None,
            is_mapping: false,
        }
    }

    /// Blocks until the GPU is done and the bytes can be read. Native only:
    /// a browser cannot wait on the GPU, it polls instead.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn wait(&mut self) -> Result<()> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.map(move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .context("waiting for the GPU to finish a readback")?;
        receiver
            .recv()
            .context("receiving the readback buffer's mapping")?
            .context("mapping the readback buffer")
    }

    /// Ready once the bytes can be read.
    pub(crate) fn poll_mapped(&mut self, cx: &mut Context<'_>) -> Poll<Result<()>> {
        // The map callback fires when some thread processes the GPU's
        // completed work - a `queue.submit`, or a `Runtime::poll_device`,
        // since a frame may submit nothing; this poll adds a non-blocking
        // one so a readback already done answers at once.
        let mapping = match &self.mapping {
            Some(mapping) => mapping.clone(),
            None => {
                let mapping = Arc::new(Mutex::new(Mapping::default()));
                let shared = mapping.clone();
                self.map(move |result| {
                    let waker = {
                        let mut mapping = utils::lock(&shared);
                        mapping.result = Some(result);
                        mapping.waker.take()
                    };
                    // Outside the lock: the wake may poll this future.
                    if let Some(waker) = waker {
                        waker.wake();
                    }
                });
                self.mapping = Some(mapping.clone());
                mapping
            }
        };
        // Before the lock: the callback may fire from inside this call, on
        // this very thread, and it takes the lock.
        if let Err(error) = self.device.poll(wgpu::PollType::Poll) {
            return Poll::Ready(Err(Error::from(error).context("reading back from the GPU")));
        }
        let mut mapping = utils::lock(&mapping);
        match mapping.result.take() {
            Some(mapped) => Poll::Ready(mapped.context("mapping the readback buffer")),
            None => {
                mapping.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }

    /// `read` of the mapped bytes, once `wait` or `poll_mapped` said they
    /// can be read; the buffer is unmapped after.
    pub(crate) fn read<T>(&mut self, read: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
        let read = {
            let bytes = self
                .bytes()
                .get_mapped_range()
                .context("reading the mapped readback buffer")?;
            // The range must be gone before the buffer is unmapped.
            read(&bytes)
        };
        self.buffer.unmap();
        self.is_mapping = false;
        read
    }

    /// Asks for the bytes to be mapped; `on_mapped` runs once they are, or
    /// once the mapping failed.
    fn map(
        &mut self,
        on_mapped: impl FnOnce(std::result::Result<(), wgpu::BufferAsyncError>) + Send + 'static,
    ) {
        self.bytes().map_async(wgpu::MapMode::Read, on_mapped);
        self.is_mapping = true;
    }

    fn bytes(&self) -> wgpu::BufferSlice<'_> {
        self.buffer.slice(..self.len)
    }
}

impl Drop for MappedRead {
    fn drop(&mut self) {
        // Aborts a pending mapping, releases a done one: unmapping a buffer
        // that is neither is a GPU error.
        if self.is_mapping {
            self.buffer.unmap();
        }
    }
}

/// A buffer the GPU copies `size_in_bytes` into for the CPU to read.
pub(crate) fn acquire_readback_buffer(
    ctx: &FrameContext<'_>,
    size_in_bytes: u64,
) -> Result<PooledBuffer> {
    ctx.store.acquire_buffer(
        ctx.gpu,
        &BufferSpec {
            size: padded_buffer_size(size_in_bytes as usize),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        },
    )
}
