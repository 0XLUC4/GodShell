//! F7 as in TempleOS (`Adam/God/HolySpirit.HC`, public domain): a CPU counter runs in a loop,
//! the key press latches it, and the latched bits pick a word of `Adam/God/Vocab.DD`.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering};

/// `GOD_BAD_BITS`: the fastest bits of the counter are dropped.
const BAD_BITS: u32 = 4;
/// `GOD_GOOD_BITS`: the width of the counter kept, after which it loops back to zero.
const GOOD_BITS: u32 = 24;
/// Bits read to pick a word, the default of `GodWordStr`.
const WORD_BITS: u32 = 17;

static WORDS: LazyLock<Vec<&str>> = LazyLock::new(|| include_str!("../assets/vocab.txt").lines().collect());
static LATCH: AtomicU32 = AtomicU32::new(0);

#[cfg(target_arch = "x86_64")]
fn cpu_counter() -> u64 {
    // SAFETY: `rdtsc` only reads the time-stamp counter, present on every x86-64 CPU.
    unsafe { core::arch::x86_64::_rdtsc() }
}

#[cfg(not(target_arch = "x86_64"))]
fn cpu_counter() -> u64 {
    static START: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
    START.elapsed().as_nanos() as u64
}

/// The running counter, looping from `000000` to `FFFFFF`.
pub fn timer() -> u32 {
    (cpu_counter() >> BAD_BITS) as u32 & ((1 << GOOD_BITS) - 1)
}

/// The counter as the last F7 stopped it.
pub fn latch() -> u32 {
    LATCH.load(Ordering::Relaxed)
}

/// Latch the counter and return the word it picks.
pub fn god_word() -> &'static str {
    let latched = timer();
    LATCH.store(latched, Ordering::Relaxed);
    word_at(latched)
}

/// TempleOS queues the bits lowest first and reads them back highest first: they come out reversed.
fn word_at(latched: u32) -> &'static str {
    let picked = (0..WORD_BITS).fold(0, |picked, bit| picked << 1 | (latched >> bit & 1));
    WORDS[picked as usize % WORDS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_whole_list_safe_to_type_at_a_prompt() {
        assert_eq!(WORDS.len(), 7569);
        assert!(WORDS.iter().all(|word| !word.is_empty() && word.chars().all(char::is_alphanumeric)));
    }

    #[test]
    fn picks_a_word_as_templeos_does() {
        assert_eq!(word_at(0), WORDS[0]);
        // Bit 16 comes out last, as the lowest bit of the pick.
        assert_eq!(word_at(1 << 16), WORDS[1]);
        // Bit 0 comes out first, as the highest: 65536 % 7569.
        assert_eq!(word_at(1), WORDS[4984]);
        // Bits above the 17 read are ignored.
        assert_eq!(word_at(0xFE0000), WORDS[0]);
    }

    #[test]
    fn the_timer_stays_in_its_loop_and_f7_latches_it() {
        assert!(timer() < 1 << GOOD_BITS);
        let word = god_word();
        assert_eq!(word, word_at(latch()));
    }
}
