use crate::gpu::cache_store::KeyAsked;
use crate::prelude::*;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

/// A readback not yet on the CPU: a `T` decoded from the bytes the GPU
/// copied, then kept in the store under its key when it is `KeptAs` one, for
/// the next readback of that key. A future, so a task awaits it without
/// holding a thread; `wait_and_read` blocks for a caller outside any lane.
/// See `63-NDI Output.md`.
pub struct PendingReadback<T>(ReadbackState<T>);

/// Turns the mapped bytes into what was read back.
type Decode<T> = Box<dyn FnOnce(&[u8]) -> Result<T> + Send + Sync>;

enum ReadbackState<T> {
    /// On the CPU already, until it is taken.
    Ready(Option<T>),
    /// Submitted to the GPU.
    InFlight {
        read: ReadbackMapping,
        decode: Decode<T>,
        kept_as: Option<KeptAs<T>>,
    },
}

/// Where a readback is kept once read: in `store`, under `key`, as the
/// `Data` its `twin` makes of it.
pub(crate) struct KeptAs<T> {
    twin: fn(&T) -> Data,
    store: CacheStore,
    key: Key,
}

impl<T> KeptAs<T> {
    /// Kept only when `key` was `asked` for `Again`, as an upload is
    /// (`FrameContext::find_twin_and_record_ask`): what is read back once
    /// (an export's frames) is never read again.
    pub(crate) fn when_asked_again(
        asked: KeyAsked,
        twin: fn(&T) -> Data,
        store: CacheStore,
        key: Key,
    ) -> Option<Self> {
        match asked {
            KeyAsked::Again => Some(Self { twin, store, key }),
            KeyAsked::FirstTime => None,
        }
    }
}

impl<T> PendingReadback<T> {
    pub(crate) fn ready(read_back: T) -> Self {
        Self(ReadbackState::Ready(Some(read_back)))
    }

    /// `decode` of what `read` maps, kept as `kept_as` says once read.
    pub(crate) fn in_flight(
        read: ReadbackMapping,
        decode: impl FnOnce(&[u8]) -> Result<T> + Send + Sync + 'static,
        kept_as: Option<KeptAs<T>>,
    ) -> Self {
        Self(ReadbackState::InFlight {
            read,
            decode: Box::new(decode),
            kept_as,
        })
    }

    /// Blocks until the GPU is done and the result is here. Native only: a
    /// browser cannot wait on the GPU, it awaits the future instead.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_and_read(mut self) -> Result<T> {
        if let ReadbackState::InFlight { read, .. } = &mut self.0 {
            read.wait()?;
        }
        self.read_mapped()
    }

    /// The result, once it was on the CPU or is mapped.
    fn read_mapped(&mut self) -> Result<T> {
        match std::mem::replace(&mut self.0, ReadbackState::Ready(None)) {
            ReadbackState::Ready(read_back) => {
                read_back.internal_context("a readback was read twice")
            }
            ReadbackState::InFlight {
                mut read,
                decode,
                kept_as,
            } => {
                let read_back = read.read(decode)?;
                if let Some(KeptAs { twin, store, key }) = kept_as {
                    store.publish(
                        Arc::new(KeyedOutputs::single(key, twin(&read_back))),
                        Retention::UntilIdle,
                    );
                }
                Ok(read_back)
            }
        }
    }
}

impl<T: Unpin> Future for PendingReadback<T> {
    type Output = Result<T>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if let ReadbackState::InFlight { read, .. } = &mut self.0 {
            match read.poll_mapped(cx) {
                Poll::Ready(Ok(())) => {}
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => return Poll::Pending,
            }
        }
        Poll::Ready(self.read_mapped())
    }
}

impl<T> std::fmt::Debug for PendingReadback<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            ReadbackState::Ready(_) => formatter.write_str("PendingReadback(Ready)"),
            ReadbackState::InFlight { .. } => formatter.write_str("PendingReadback(InFlight)"),
        }
    }
}

/// A copy submitted to the GPU, into `buffer`, mapped for the CPU to read
/// once done: what a `PendingReadback` polls, or `wait`s on.
pub(crate) struct ReadbackMapping {
    /// At least `size_in_bytes`: a pooled buffer's size rounds up.
    buffer: PooledBuffer,
    device: wgpu::Device,
    /// The bytes read, from the start of `buffer`.
    size_in_bytes: u64,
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

impl ReadbackMapping {
    pub(crate) fn new(buffer: PooledBuffer, device: wgpu::Device, size_in_bytes: u64) -> Self {
        Self {
            buffer,
            device,
            size_in_bytes,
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

    /// `decode` of the mapped bytes, once `wait` or `poll_mapped` said they
    /// can be read; the buffer is unmapped after.
    pub(crate) fn read<T>(&mut self, decode: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
        let decoded = {
            let bytes = self
                .bytes()
                .get_mapped_range()
                .context("reading the mapped readback buffer")?;
            // The range must be gone before the buffer is unmapped.
            decode(&bytes)
        };
        self.buffer.unmap();
        self.is_mapping = false;
        decoded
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
        self.buffer.slice(..self.size_in_bytes)
    }
}

impl Drop for ReadbackMapping {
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
