//! Pure: does a script file's name belong to a video's title? Scripts are shared named after
//! the scene ("Studio - Performer - Scene title.funscript"), videos are titled by whoever
//! posted them, so names are compared as sets of meaningful words.

use std::collections::HashSet;

/// Words that say nothing about which video it is.
const NOISE: &[&str] = &[
    "funscript", "mp4", "mkv", "webm", "mov", "avi", "m4v", "wmv", "1080p", "720p", "480p", "360p", "2160p", "1440p", "4k",
    "uhd", "hd", "fhd", "sd", "60fps", "30fps", "fps", "hq", "vr", "the", "a", "an", "and", "with", "in", "on", "of", "to",
    "for", "at", "by", "is", "my", "her", "his", "x", "ft", "feat", "full", "video", "scene", "part", "official", "new",
    "free", "watch", "porn", "xxx", "com", "www", "script", "pt",
];

fn meaningful(name: &str) -> impl Iterator<Item = String> + '_ {
    let stem = match name.rsplit_once('.') {
        Some((stem, ext)) if ext.len() <= 9 && !ext.contains(' ') => stem,
        _ => name,
    };
    stem.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() > 1 && !NOISE.contains(&w.as_str()))
        .filter(|w| !(w.chars().all(|c| c.is_ascii_digit()) && w.len() < 3))
}

/// The meaningful words of a name, lower case, without its file extension.
pub fn words(name: &str) -> HashSet<String> {
    meaningful(name).collect()
}

/// A search for a title: its first `max` meaningful words, in order, each once.
pub fn query(title: &str, max: usize) -> String {
    let mut seen = HashSet::new();
    meaningful(title).filter(|w| seen.insert(w.clone())).take(max).collect::<Vec<_>>().join(" ")
}

/// How well a script named with `script` words fits a video titled with `title` words, from 0
/// to 1. Zero unless they share at least two words, or the script's only word.
pub fn score(script: &HashSet<String>, title: &HashSet<String>) -> f64 {
    if script.is_empty() || title.is_empty() {
        return 0.0;
    }
    let shared = script.intersection(title).count();
    if shared < 2 && !(shared == 1 && script.len() == 1) {
        return 0.0;
    }
    // Most of the script's name should be in the title; extra words in the title (the site's
    // name, tags) count for less.
    let of_script = shared as f64 / script.len() as f64;
    let of_title = shared as f64 / title.len() as f64;
    0.75 * of_script + 0.25 * of_title
}

/// Below this, a pair is not offered.
pub const GOOD_ENOUGH: f64 = 0.6;

/// The best of `scripts` (as `words`) for a video titled `title`, with its score, if any is
/// good enough.
pub fn best<'a, T>(title: &str, scripts: impl IntoIterator<Item = (&'a HashSet<String>, T)>) -> Option<(T, f64)> {
    let title = words(title);
    scripts
        .into_iter()
        .map(|(script, item)| (item, score(script, &title)))
        .filter(|(_, s)| *s >= GOOD_ENOUGH)
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(words: &[&str]) -> HashSet<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn names_are_reduced_to_their_meaningful_words() {
        assert_eq!(words("Studio Name - Jane Doe - Morning Swim [1080p].funscript"), set(&["studio", "name", "jane", "doe", "morning", "swim"]));
        assert_eq!(words("morning_swim.v2.mp4"), set(&["morning", "swim", "v2"]), "underscores and dots split words");
        assert!(words("01 - 2 - .funscript").is_empty(), "bare small numbers say nothing");
        assert!(words("Scene 4821").contains("4821"), "long numbers are often ids");
    }

    #[test]
    fn a_search_keeps_the_title_s_order_without_noise() {
        assert_eq!(query("Jane Doe - Morning Swim [1080p] - Jane Doe", 8), "jane doe morning swim");
        assert_eq!(query("one two three four", 2), "one two");
        assert_eq!(query("HD 720p", 8), "");
    }

    #[test]
    fn a_script_matches_the_video_it_was_made_for() {
        let mine = words("Jane Doe - Morning Swim.funscript");
        let other = words("John Roe - Evening Run.funscript");
        let found = best("Morning Swim with Jane Doe - SiteName", [(&mine, "mine"), (&other, "other")]);
        assert_eq!(found.map(|(name, _)| name), Some("mine"));
    }

    #[test]
    fn one_shared_word_is_not_a_match() {
        let script = words("Jane Doe - Morning Swim.funscript");
        assert_eq!(best("Morning news", [(&script, ())]), None);
        assert_eq!(score(&words("Doe.funscript"), &words("Jane Doe at home")), 0.75 + 0.25 / 3.0);
    }

    #[test]
    fn nothing_matches_an_empty_title() {
        let script = words("Jane Doe - Morning Swim.funscript");
        assert_eq!(best("", [(&script, ())]), None);
        assert_eq!(best("1080p HD", [(&script, ())]), None);
    }
}
