use super::*;
use crate::Runtime;
use crate::graph::in_frame;
use utils::SeededRandom;

/// Deterministic pseudo-random words, below `bound`.
fn random_words(length: usize, bound: u64, seed: u64) -> Vec<u32> {
    let mut random = SeededRandom::new(seed);
    (0..length)
        .map(|_| (random.next_u64() % bound) as u32)
        .collect()
}

/// The key words and values sorted by a stable sort on the CPU.
fn sorted_on_cpu(keys: &[Vec<u32>], values: &[u32]) -> (Vec<Vec<u32>>, Vec<u32>) {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by_key(|&index| keys.iter().map(|word| word[index]).collect::<Vec<_>>());
    (
        keys.iter()
            .map(|word| order.iter().map(|&index| word[index]).collect())
            .collect(),
        order.iter().map(|&index| values[index]).collect(),
    )
}

/// Each word of `keys`, of `bits`, returned.
fn key_words(keys: &[Vec<u32>], bits: KeyBits) -> Vec<KeyWord> {
    keys.iter()
        .enumerate()
        .map(|(index, word)| KeyWord {
            buffer: BufferData::from_cpu(Key::of(&("key", index)), word.clone()),
            bits,
            output_cache_key: Some(Key::of(&("sorted", index))),
        })
        .collect()
}

fn values_of(values: &[u32]) -> (BufferData, Key) {
    (
        BufferData::from_cpu(Key::of(&"values"), values.to_vec()),
        Key::of(&"sorted values"),
    )
}

fn read(buffer: &BufferData, ctx: &mut FrameContext<'_>) -> Vec<u32> {
    buffer
        .to_cpu(ctx)
        .unwrap()
        .elements::<u32>()
        .unwrap()
        .to_vec()
}

/// The key words and values, sorted on the GPU, read back.
fn sorted_on_gpu(
    runtime: &Runtime,
    keys: Vec<KeyWord>,
    values: &[u32],
) -> (Vec<Vec<u32>>, Vec<u32>) {
    let store = CacheStore::default();
    in_frame(runtime, &store, 1, |ctx| {
        let (keys, values) = sorted_by_keys(keys, values_of(values), ctx).unwrap();
        (
            keys.iter().map(|word| read(word, ctx)).collect(),
            read(&values, ctx),
        )
    })
}

fn tile(runtime: &Runtime) -> usize {
    WorkgroupLayout::of(runtime.gpu()).unwrap().tile() as usize
}

/// Random keys of every bit, and keys of a few values, many of them
/// equal, whose values keep their order: across lengths filling no
/// tile, one past a tile, several tiles, and too many tiles for the
/// scatter to sum their offsets.
#[test]
fn keys_are_sorted_as_a_stable_sort_does() {
    let runtime = Runtime::new_headless().unwrap();
    let tile = tile(&runtime);
    let scanned = (MAX_TILES_SUMMED_IN_SCATTER as usize + 2) * tile + 3;
    for length in [0, 1, 1000, tile + 1, 5 * tile + 17, scanned] {
        for bound in [1 << 32, 5] {
            let keys = vec![random_words(length, bound, length as u64)];
            let values: Vec<u32> = (0..length as u32).collect();
            assert_eq!(
                sorted_on_gpu(&runtime, key_words(&keys, KeyBits::All), &values),
                sorted_on_cpu(&keys, &values),
                "{length} keys below {bound}"
            );
        }
    }
}

#[test]
fn a_million_keys_are_sorted() {
    let runtime = Runtime::new_headless().unwrap();
    let keys = vec![random_words(1 << 20, 1 << 32, 7)];
    let values = random_words(1 << 20, 1 << 32, 8);
    // Not `assert_eq!`, which would print two million elements.
    assert!(
        sorted_on_gpu(&runtime, key_words(&keys, KeyBits::All), &values)
            == sorted_on_cpu(&keys, &values)
    );
}

/// The first word decides, the second among equal firsts: (cell,
/// element id).
#[test]
fn a_key_of_two_words_sorts_by_the_first_then_the_second() {
    let runtime = Runtime::new_headless().unwrap();
    let length = 3 * tile(&runtime) + 5;
    let keys = vec![
        random_words(length, 40, 1),
        random_words(length, 1 << 32, 2),
    ];
    let values: Vec<u32> = (0..length as u32).collect();
    assert_eq!(
        sorted_on_gpu(&runtime, key_words(&keys, KeyBits::All), &values),
        sorted_on_cpu(&keys, &values)
    );
}

/// A word below its capacity sorts in fewer passes to the same order: an
/// index below the capacity, then a word of all its bits.
#[test]
fn words_below_their_capacity_are_sorted_as_a_stable_sort_does() {
    let runtime = Runtime::new_headless().unwrap();
    let length = 3 * tile(&runtime) + 5;
    let cells = random_words(length, length as u64, 3);
    let element_ids = random_words(length, 1 << 32, 4);
    let values: Vec<u32> = (0..length as u32).collect();
    let keys = vec![cells, element_ids];
    let mut words = key_words(&keys, KeyBits::All);
    words[0].bits = KeyBits::BelowCapacity;
    assert_eq!(
        sorted_on_gpu(&runtime, words, &values),
        sorted_on_cpu(&keys, &values)
    );
}

/// A word of keys below its capacity sorts in a pass per 8 bits of that
/// capacity's next power of two, one of a single key in none; a word of its
/// low bits alone, in a pass per 8 of them, whatever the capacity.
#[test]
fn a_word_below_its_capacity_sorts_in_a_pass_per_digit_it_uses() {
    for (capacity, passes) in [(0, 0), (1, 0), (2, 1), (256, 1), (257, 2), (1 << 20, 3)] {
        assert_eq!(
            passes_of(KeyBits::BelowCapacity, capacity),
            passes,
            "a capacity of {capacity}"
        );
    }
    assert_eq!(passes_of(KeyBits::All, 1), 4);
    assert_eq!(passes_of(KeyBits::Low(16), 1 << 20), 2);
    assert_eq!(passes_of(KeyBits::Low(17), 1), 3);
}

/// A word only sorted by is not returned: the values and the returned
/// words come out sorted by both.
#[test]
fn a_key_word_not_returned_is_not_output() {
    let runtime = Runtime::new_headless().unwrap();
    let length = 2 * tile(&runtime) + 7;
    let keys = vec![
        random_words(length, 30, 5),
        random_words(length, 1 << 32, 6),
    ];
    let values: Vec<u32> = (0..length as u32).collect();
    let mut words = key_words(&keys, KeyBits::All);
    words[1].output_cache_key = None;
    let (sorted_keys, sorted_values) = sorted_on_gpu(&runtime, words, &values);
    let (expected_keys, expected_values) = sorted_on_cpu(&keys, &values);
    assert_eq!(sorted_keys, expected_keys[..1]);
    assert_eq!(sorted_values, expected_values);
}

/// A signed key would sort its negatives after its positives.
#[test]
fn a_key_word_not_of_u32s_is_refused() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    in_frame(&runtime, &store, 1, |ctx| {
        let keys = vec![KeyWord {
            buffer: BufferData::from_cpu(Key::of(&"keys"), vec![-1_i32, 2]),
            bits: KeyBits::All,
            output_cache_key: None,
        }];
        assert!(sorted_by_keys(keys, values_of(&[0, 1]), ctx).is_err());
    });
}

#[test]
fn keys_of_every_bit_are_sorted() {
    let runtime = Runtime::new_headless().unwrap();
    let keys = vec![vec![
        u32::MAX,
        0,
        1 << 31,
        u32::MAX,
        0,
        255,
        256,
        u32::MAX - 1,
    ]];
    let values = vec![u32::MAX, 1, 2, 3, 0, 5, 6, 7];
    assert_eq!(
        sorted_on_gpu(&runtime, key_words(&keys, KeyBits::All), &values),
        (
            vec![vec![
                0,
                0,
                255,
                256,
                1 << 31,
                u32::MAX - 1,
                u32::MAX,
                u32::MAX
            ]],
            vec![1, 0, 5, 6, 2, 7, u32::MAX, 3],
        )
    );
}

/// Only the elements the GPU counts are sorted, and every output is
/// counted by that count.
#[test]
fn a_count_on_the_gpu_sorts_only_the_counted_elements() {
    let runtime = Runtime::new_headless().unwrap();
    let store = CacheStore::default();
    let length = 2 * tile(&runtime) + 3;
    let counted = tile(&runtime) + 9;
    let keys = random_words(length, 1 << 32, 3);
    let values: Vec<u32> = (0..length as u32).collect();
    let (sorted_keys, sorted_values) = in_frame(&runtime, &store, 1, |ctx| {
        let count = CountData::Known(counted as u32).into_writable(ctx).unwrap();
        let values = BufferData::from_cpu(Key::of(&"values"), values.clone())
            .into_writable(Key::of(&"values on the GPU"), U32, ctx)
            .unwrap()
            .counted_by(count)
            .unwrap();
        let (keys, values) = sorted_by_keys(
            key_words(std::slice::from_ref(&keys), KeyBits::All),
            (values, Key::of(&"sorted values")),
            ctx,
        )
        .unwrap();
        (read(&keys[0], ctx), read(&values, ctx))
    });
    let (expected_keys, expected_values) =
        sorted_on_cpu(&[keys[..counted].to_vec()], &values[..counted]);
    assert_eq!(sorted_keys, expected_keys[0]);
    assert_eq!(sorted_values, expected_values);
}
