use super::pool::texture_bytes;
use super::trim::FREE_LIFETIME_IN_PULLS;
use super::*;
use crate::Runtime;

fn spec() -> TextureSpec {
    TextureSpec {
        size: ImageSize::new(4, 4).unwrap(),
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        mip_level_count: 1,
    }
}

#[test]
fn a_released_texture_is_the_next_acquire_of_its_spec() {
    let runtime = Runtime::new_headless().unwrap();
    let gpu = runtime.gpu();
    let store = CacheStore::default();
    let first = store.acquire_texture(gpu, &spec()).unwrap();
    let held = store.acquire_texture(gpu, &spec()).unwrap();
    assert_ne!(*first, *held);
    let released = (*first).clone();
    drop(first);
    assert_eq!(*store.acquire_texture(gpu, &spec()).unwrap(), released);
}

/// Another thread's frame, submitted first, would write it before the
/// open frame's commands read it; the open frame itself may reuse it.
#[test]
fn a_texture_released_in_an_open_frame_is_kept_from_other_threads_until_it_is_submitted() {
    let runtime = Runtime::new_headless().unwrap();
    let gpu = runtime.gpu().clone();
    let store = CacheStore::default();
    let frame = OpenFrame::begin();
    let texture = store.acquire_texture(&gpu, &spec()).unwrap();
    let released = (*texture).clone();
    drop(texture);
    let other_thread = {
        let (store, gpu) = (store.clone(), gpu.clone());
        move || (*store.acquire_texture(&gpu, &spec()).unwrap()).clone()
    };
    assert_ne!(
        std::thread::spawn(other_thread.clone()).join().unwrap(),
        released
    );
    let reacquired = store.acquire_texture(&gpu, &spec()).unwrap();
    assert_eq!(*reacquired, released);
    drop(reacquired);
    frame.on_submitted();
    assert_eq!(std::thread::spawn(other_thread).join().unwrap(), released);
}

/// A key is built once per type: another type under the same key is
/// another memo.
#[test]
fn a_memo_is_built_once_per_type_and_key() {
    let store = CacheStore::default();
    let key = Key::of(&1u64);
    let first = store.memo(key, || Ok(1u32)).unwrap();
    assert!(Arc::ptr_eq(&first, &store.memo(key, || Ok(2u32)).unwrap()));
    assert_eq!(*store.memo(key, || Ok(3u64)).unwrap(), 3);
}

/// A build that fails is not kept: the next ask builds again.
#[test]
fn a_failed_memo_build_is_not_kept() {
    let store = CacheStore::default();
    let key = Key::of(&1u64);
    assert!(
        store
            .memo::<u32>(key, || Err(internal_error!("failed")))
            .is_err()
    );
    assert_eq!(*store.memo(key, || Ok(2u32)).unwrap(), 2);
}

/// Publishes, under `key`, an image holding a texture of its own.
fn publish_texture(store: &CacheStore, gpu: &GpuDevice, key: u64) -> Key {
    let key = Key::of(&key);
    let texture = store.acquire_texture(gpu, &spec()).unwrap();
    store.publish(Arc::new(KeyedOutputs {
        key,
        outputs: vec![Data::Image(ImageData::from_gpu(
            key,
            texture,
            ColorSpace::Srgb,
        ))],
        warnings: Vec::new(),
    }));
    key
}

/// A decoded image, a file's bytes: what lives on the CPU survives the
/// device.
#[test]
fn a_lost_device_takes_the_entries_holding_gpu_objects_only() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let on_cpu = Key::of(&1u64);
    store.publish(Arc::new(KeyedOutputs {
        key: on_cpu,
        outputs: vec![Data::Bytes(BytesData(Arc::new(vec![1, 2, 3])))],
        warnings: Vec::new(),
    }));
    let on_gpu = publish_texture(&store, runtime.gpu(), 2);
    store.forget_device();
    assert!(store.get(on_cpu).is_some());
    assert!(store.get(on_gpu).is_none());
}

/// After a device loss, what was lent before belongs to the lost device.
#[test]
fn a_texture_lent_before_a_clear_is_not_lent_again() {
    let runtime = Runtime::new_headless().unwrap();
    let gpu = runtime.gpu();
    let store = CacheStore::default();
    let before = store.acquire_texture(gpu, &spec()).unwrap();
    let lost = (*before).clone();
    store.clear();
    drop(before);
    assert_ne!(*store.acquire_texture(gpu, &spec()).unwrap(), lost);
}

/// A free allocation holds no content: unused for long, it goes even
/// under the cap.
#[test]
fn a_free_allocation_nobody_takes_goes_whatever_the_caps() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    store.begin_pull(PullId(1));
    drop(store.acquire_texture(runtime.gpu(), &spec()).unwrap());
    let unlimited = MemoryBytes {
        vram: u64::MAX,
        ram: u64::MAX,
    };
    store.begin_pull(PullId(1 + FREE_LIFETIME_IN_PULLS));
    store.trim(unlimited);
    assert_eq!(store.bytes_in_use().vram, texture_bytes(&spec()));
    store.begin_pull(PullId(2 + FREE_LIFETIME_IN_PULLS));
    store.trim(unlimited);
    assert_eq!(store.bytes_in_use().vram, 0);
}

/// Over the cap, the free allocations go first, then the least recently
/// used entries, and what the current pull used stays whatever the cap.
#[test]
fn trimming_drops_the_least_recently_used_and_never_what_this_pull_used() {
    let runtime = Runtime::new_headless().unwrap();
    let gpu = runtime.gpu();
    let store = CacheStore::default();
    let one_texture = texture_bytes(&spec());
    store.begin_pull(PullId(1));
    let old = publish_texture(&store, gpu, 1);
    store.begin_pull(PullId(2));
    let recent = publish_texture(&store, gpu, 2);
    store.begin_pull(PullId(3));
    let used_now = publish_texture(&store, gpu, 3);
    // Free once released, last: an acquire would take it again.
    drop(store.acquire_texture(gpu, &spec()).unwrap());
    assert_eq!(store.bytes_in_use().vram, 4 * one_texture);

    store.trim(MemoryBytes {
        vram: 2 * one_texture,
        ram: u64::MAX,
    });
    assert!(store.get(old).is_none());
    assert!(store.get(recent).is_some());
    assert_eq!(store.bytes_in_use().vram, 2 * one_texture);

    store.begin_pull(PullId(4));
    assert!(store.get(used_now).is_some());
    store.trim(MemoryBytes::ZERO);
    assert!(store.get(recent).is_none());
    assert!(store.get(used_now).is_some());
    assert_eq!(store.bytes_in_use().vram, one_texture);
}
