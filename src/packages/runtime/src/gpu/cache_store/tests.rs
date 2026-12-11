use super::pool::texture_bytes;
use super::trim::{FREE_LIFETIME, IDLE_LIFETIME};
use super::*;
use crate::Runtime;
use std::time::Duration;

const UNLIMITED: MemoryBytes = MemoryBytes {
    vram: u64::MAX,
    ram: u64::MAX,
};

/// A pull beginning at `since_start` on the store's clock.
fn begin_pull_at(store: &CacheStore, pull: u64, since_start: Duration) {
    store.begin_pull(PullId(pull));
    store.set_time(since_start);
}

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
    let on_another_thread = |acquire| {
        std::thread::Builder::new()
            .name("other thread".into())
            .spawn(acquire)
            .unwrap()
            .join()
            .unwrap()
    };
    assert_ne!(on_another_thread(other_thread.clone()), released);
    let reacquired = store.acquire_texture(&gpu, &spec()).unwrap();
    assert_eq!(*reacquired, released);
    drop(reacquired);
    frame.hand_over_releases();
    assert_eq!(on_another_thread(other_thread), released);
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

/// Publishes, under `key`, an image holding a texture of its own, kept
/// until idle.
fn publish_texture(store: &CacheStore, gpu: &GpuDevice, key: u64) -> Key {
    publish_texture_with(store, gpu, key, Retention::UntilIdle)
}

fn publish_texture_with(
    store: &CacheStore,
    gpu: &GpuDevice,
    key: u64,
    retention: Retention,
) -> Key {
    let key = Key::of(&key);
    let texture = store.acquire_texture(gpu, &spec()).unwrap();
    store.publish(
        Arc::new(KeyedOutputs::single(
            key,
            Data::Image(ImageData::from_gpu(
                key,
                texture,
                Stored::SRGB_U8_STRAIGHT,
                ImageSpan::default(),
            )),
        )),
        retention,
    );
    key
}

/// A decoded image, a file's bytes: what lives on the CPU survives the
/// device.
#[test]
fn a_lost_device_takes_the_entries_holding_gpu_objects_only() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let on_cpu = Key::of(&1u64);
    store.publish(
        Arc::new(KeyedOutputs::single(
            on_cpu,
            Data::Bytes(BytesData(Arc::new(vec![1, 2, 3]))),
        )),
        Retention::UntilIdle,
    );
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
    begin_pull_at(&store, 2, FREE_LIFETIME);
    store.trim(UNLIMITED);
    assert_eq!(store.bytes_in_use().vram, texture_bytes(&spec()));
    begin_pull_at(&store, 3, FREE_LIFETIME + Duration::from_millis(1));
    store.trim(UNLIMITED);
    assert_eq!(store.bytes_in_use().vram, 0);
}

/// What changes with time goes once nobody used it for a while, under the
/// caps too; a costly constant, and what a simulation still holds, stay.
#[test]
fn an_entry_kept_until_idle_goes_once_unused_for_a_while() {
    let runtime = Runtime::new_headless().unwrap();
    let gpu = runtime.gpu();
    let store = CacheStore::default();
    store.begin_pull(PullId(1));
    let idle = publish_texture(&store, gpu, 1);
    let constant = publish_texture_with(&store, gpu, 2, Retention::WhileBudgetAllows);
    let held_key = publish_texture(&store, gpu, 3);
    let held = store.get(held_key).unwrap();
    let sampler = Key::of(&4u64);
    store.publish(
        Arc::new(KeyedOutputs::single(
            sampler,
            Data::Sampler(
                gpu.device
                    .create_sampler(&wgpu::SamplerDescriptor::default()),
            ),
        )),
        Retention::Compiled,
    );
    begin_pull_at(&store, 2, IDLE_LIFETIME);
    store.trim(UNLIMITED);
    assert!(store.holds(idle));
    begin_pull_at(&store, 3, IDLE_LIFETIME + Duration::from_millis(1));
    store.trim(UNLIMITED);
    assert!(!store.holds(idle));
    assert!(store.holds(constant));
    assert!(store.holds(held_key));
    assert!(store.holds(sampler));
    drop(held);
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

/// A store filled up to its cap makes room for a bigger allocation by
/// dropping what it holds unused, never what the current pull used.
#[test]
fn room_is_made_by_dropping_what_the_current_pull_did_not_use() {
    let runtime = Runtime::new_headless().unwrap();
    let gpu = runtime.gpu();
    let store = CacheStore::default();
    let one_texture = texture_bytes(&spec());
    store.begin_pull(PullId(1));
    let old = publish_texture(&store, gpu, 1);
    store.begin_pull(PullId(2));
    let used_now = publish_texture(&store, gpu, 2);
    store.set_vram_cap(3 * one_texture);
    assert_eq!(store.vram_room(2 * one_texture), 2 * one_texture);
    assert!(store.get(old).is_none());
    assert!(store.get(used_now).is_some());
    assert_eq!(store.vram_room(5 * one_texture), 2 * one_texture);
}

/// Over the GPU cap, evicting an entry helps only when it returns pooled
/// memory: a sampler counts for none, and a texture something else also
/// holds stays allocated.
#[test]
fn trimming_for_the_gpu_cap_keeps_entries_that_free_no_pooled_memory() {
    let runtime = Runtime::new_headless().unwrap();
    let gpu = runtime.gpu();
    let store = CacheStore::default();
    store.begin_pull(PullId(1));
    let sampler = Key::of(&1u64);
    store.publish(
        Arc::new(KeyedOutputs::single(
            sampler,
            Data::Sampler(
                gpu.device
                    .create_sampler(&wgpu::SamplerDescriptor::default()),
            ),
        )),
        Retention::UntilIdle,
    );
    let shared = Key::of(&2u64);
    let texture = store.acquire_texture(gpu, &spec()).unwrap();
    store.publish(
        Arc::new(KeyedOutputs::single(
            shared,
            Data::Image(ImageData::from_gpu(
                shared,
                texture.clone(),
                Stored::SRGB_U8_STRAIGHT,
                ImageSpan::default(),
            )),
        )),
        Retention::UntilIdle,
    );
    store.begin_pull(PullId(2));
    store.trim(MemoryBytes {
        vram: 0,
        ram: u64::MAX,
    });
    assert!(store.get(sampler).is_some());
    assert!(store.get(shared).is_some());
}

/// An allocation made while the store is cleared belongs to the old
/// generation: it is never counted in the new one, where its release could
/// never subtract it.
#[test]
fn an_allocation_made_across_a_clear_is_not_counted() {
    let runtime = Runtime::new_headless().unwrap();
    let gpu = runtime.gpu();
    let store = CacheStore::default();
    let (_, generation) = store.take_free::<TextureAllocation>(&spec());
    store.clear();
    let texture = store
        .allocate_counted::<TextureAllocation>(gpu, &spec(), generation)
        .unwrap();
    assert_eq!(store.bytes_in_use().vram, 0);
    drop(texture);
}

/// A fresh store keeps nothing asked for once; a cleared one must not
/// remember the asks of before, or a benchmark's cold frame keeps outputs a
/// real first frame would not.
#[test]
fn a_cleared_store_forgets_the_keys_asked_for() {
    let store = CacheStore::default();
    let key = Key::of(&1u64);
    store.get_and_record_ask(key);
    store.begin_step();
    store.clear();
    assert_eq!(store.get_and_record_ask(key).1, KeyAsked::FirstTime);
}
