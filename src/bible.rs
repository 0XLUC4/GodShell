//! Random words typed with F7, from the vocabulary of TempleOS (`Adam/God/Vocab.DD`, public domain).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::LazyLock;

static WORDS: LazyLock<Vec<&str>> = LazyLock::new(|| include_str!("../assets/vocab.txt").lines().collect());

/// One word picked at random. `RandomState` gives fresh random keys without a dependency.
pub fn random_word() -> &'static str {
    let random = RandomState::new().build_hasher().finish();
    WORDS[(random % WORDS.len() as u64) as usize]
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
    fn picks_listed_and_varied_words() {
        let picks: std::collections::HashSet<_> = (0..200).map(|_| random_word()).collect();
        assert!(picks.iter().all(|word| WORDS.contains(word)));
        assert!(picks.len() > 10);
    }
}
