//! Pure: does a script file's name belong to a video's title? Scripts are shared named after
//! the scene ("Studio - Performer - Scene title.funscript"), videos are titled by whoever
//! posted them, so names are compared as sets of meaningful words.
//!
//! The same scene is titled differently from site to site ("Lana Rhodes" and "Lana Rhoades",
//! "StepSis" and "Step Sister", "fucked" and "fucks"), so words are compared loosely: folded
//! to plain lower-case letters, with their endings set aside and one slip allowed in a long
//! word. Numbers and episode codes must be exact. The words nearly every such title has
//! ("big", "ass") count for little, and a match needs at least one word that is not one of
//! them, unless the script's name has nothing else.

use std::collections::HashSet;

/// Words that say nothing about which video it is.
const NOISE: &[&str] = &[
    "funscript", "mp4", "mkv", "webm", "mov", "avi", "m4v", "wmv", "1080p", "720p", "480p", "360p", "2160p", "1440p", "4k",
    "uhd", "hd", "fhd", "sd", "60fps", "30fps", "fps", "hq", "vr", "the", "a", "an", "and", "with", "in", "on", "of", "to",
    "for", "at", "by", "is", "my", "her", "his", "x", "ft", "feat", "full", "video", "scene", "part", "official", "new",
    "free", "watch", "porn", "xxx", "com", "www", "script", "pt", "videos", "pornhub", "xvideos", "xhamster", "xnxx",
    "spankbang", "redtube", "youporn", "eporner", "tube8", "net", "org",
];

/// Words nearly every such title has: they count for little, and never make a match alone.
const COMMON: &[&str] = &[
    "big", "ass", "tit", "boob", "cock", "dick", "pussy", "fuck", "sex", "hot", "sexy", "teen", "milf", "hard", "cum",
    "creampie", "anal", "blowjob", "babe", "girl", "young", "horny", "stepsis", "stepbro", "stepmom", "stepdad",
    "stepdaughter", "stepson", "sis", "bro", "mom", "dad", "wife", "amateur", "homemade", "petite", "blonde", "brunette",
    "redhead", "latina", "ebony", "asian", "busty", "huge", "tiny", "perfect", "get", "give", "love", "ride", "pov", "booty",
    "naughty", "dirty", "wet", "deep", "rough", "first", "time", "she", "he", "me", "you", "your", "it", "so", "up", "out",
    "fucked", "fucking", "fucks", "gets", "gives", "loves", "rides", "riding", "tits", "boobs",
    // Plain English, which says little of which scene it is.
    "got", "all", "over", "tell", "tells", "after", "still", "let", "lets", "caught", "catch", "guy", "him", "them", "this",
    "that", "what", "when", "while", "just", "can", "will", "they", "we", "us", "our", "its", "are", "was", "were", "be",
    "been", "has", "have", "had", "do", "does", "did", "not", "no", "yes", "too", "very", "more", "most", "some", "any",
    "from", "into", "onto", "off", "then", "than", "there", "here", "who", "how", "why", "oh", "god", "ok", "okay",
    "really", "right", "now", "again", "back", "down", "until", "before", "every", "each", "one", "two", "gonna", "wanna",
];

/// How much a common word counts against one that names the video.
const COMMON_WEIGHT: f64 = 0.35;

fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    }
}

/// One spelling for words that mean the same here.
fn canonical(word: String) -> String {
    match word.as_str() {
        "stepsister" => "stepsis",
        "stepbrother" => "stepbro",
        "stepmother" | "stepmommy" => "stepmom",
        "stepfather" | "stepdaddy" => "stepdad",
        "sister" => "sis",
        "brother" => "bro",
        "mother" | "mommy" | "mum" => "mom",
        "father" | "daddy" => "dad",
        _ => return word,
    }
    .to_string()
}

fn meaningful(name: &str) -> Vec<String> {
    let stem = match name.rsplit_once('.') {
        Some((stem, ext)) if ext.len() <= 9 && !ext.contains(' ') => stem,
        _ => name,
    };
    // "BrattySis" is two words; accents are dropped, so "Rhoadés" is "rhoades".
    let mut spaced = String::with_capacity(stem.len() + 8);
    let mut lower_before = false;
    for c in stem.chars() {
        if lower_before && c.is_uppercase() {
            spaced.push(' ');
        }
        lower_before = c.is_lowercase();
        spaced.extend(c.to_lowercase().map(fold));
    }
    let raw: Vec<&str> = spaced.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let mut word = raw[i].to_string();
        // "Step Sis" and "StepSis" are one word.
        if word == "step" && i + 1 < raw.len() {
            word.push_str(raw[i + 1]);
            i += 1;
        }
        i += 1;
        let word = canonical(word);
        if word.chars().count() > 1 && !NOISE.contains(&word.as_str()) && !(word.chars().all(|c| c.is_ascii_digit()) && word.len() < 3) {
            out.push(word);
        }
    }
    out
}

/// The meaningful words of a name, lower case, without its file extension.
pub fn words(name: &str) -> HashSet<String> {
    meaningful(name).into_iter().collect()
}

/// A search for a title: its first `max` meaningful words, in order, each once.
pub fn query(title: &str, max: usize) -> String {
    let mut seen = HashSet::new();
    meaningful(title).into_iter().filter(|w| seen.insert(w.clone())).take(max).collect::<Vec<_>>().join(" ")
}

/// A word without its ending: "fucked", "fucks" and "fucking" are all "fuck".
pub fn stem(word: &str) -> &str {
    for (end, min) in [("ing", 6), ("ed", 5), ("es", 5), ("s", 4)] {
        if word.len() >= min && word.ends_with(end) && !(end == "s" && word.ends_with("ss")) {
            return &word[..word.len() - end.len()];
        }
    }
    word
}

/// True for a word nearly every such title has.
pub fn is_common(word: &str) -> bool {
    COMMON.contains(&word) || COMMON.contains(&stem(word))
}

/// True for an episode or part code ("s5", "e2", "ep3"): sites write them differently or
/// leave them out, so they count for little.
fn is_code(word: &str) -> bool {
    word.len() <= 5 && word.chars().any(|c| c.is_ascii_digit()) && word.chars().any(|c| c.is_ascii_alphabetic())
}

/// True for a word that names the video: a performer, a studio, what happens in it.
pub fn names(word: &str) -> bool {
    !is_common(word) && !is_code(word) && !word.chars().all(|c| c.is_ascii_digit())
}

fn weight(word: &str) -> f64 {
    if is_common(word) || is_code(word) {
        COMMON_WEIGHT
    } else {
        1.0
    }
}

/// True if `a` and `b` are at most `max` single-letter edits apart.
fn within(a: &str, b: &str, max: usize) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        let mut best = row[0];
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = if ca == cb { previous } else { 1 + previous.min(row[j]).min(here) };
            previous = here;
            best = best.min(row[j + 1]);
        }
        if best > max {
            return false;
        }
    }
    row[b.len()] <= max
}

/// True if two words are the same word as titles write it: equal, equal but for their
/// endings, or one slip apart in a word of five letters or more (two from nine). Words with
/// digits in them (numbers, "s5e2") must be equal.
pub fn same_word(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.chars().any(|c| c.is_ascii_digit()) || b.chars().any(|c| c.is_ascii_digit()) {
        return false;
    }
    let (sa, sb) = (stem(a), stem(b));
    if sa == sb {
        return true;
    }
    let shorter = a.chars().count().min(b.chars().count());
    let max = match shorter {
        9.. => 2,
        5.. => 1,
        _ => return false,
    };
    within(sa, sb, max)
}

fn found_in(word: &str, other: &HashSet<String>) -> bool {
    other.contains(word) || other.iter().any(|o| same_word(word, o))
}

/// How well a script named with `script` words fits a video titled with `title` words, from 0
/// to 1. Zero unless they share at least two words, or the script's only word, and at least
/// one of the shared words names the video (is not common), when the script's name has one.
pub fn score(script: &HashSet<String>, title: &HashSet<String>) -> f64 {
    if script.is_empty() || title.is_empty() {
        return 0.0;
    }
    let (mut shared, mut naming, mut have, mut total) = (0, false, 0.0, 0.0);
    for word in script {
        let w = weight(word);
        total += w;
        if found_in(word, title) {
            shared += 1;
            have += w;
            naming |= names(word);
        }
    }
    if shared < 2 && !(shared == 1 && script.len() == 1) {
        return 0.0;
    }
    if !naming && script.iter().any(|w| names(w)) {
        return 0.0;
    }
    let (mut title_have, mut title_total) = (0.0, 0.0);
    for word in title {
        let w = weight(word);
        title_total += w;
        if found_in(word, script) {
            title_have += w;
        }
    }
    // A name of one or two words that name anything ("Skylar Vox") is in every title of that
    // performer: it fits only a title that says little more.
    let script_naming = script.iter().filter(|w| names(w)).count();
    let title_naming: Vec<&String> = title.iter().filter(|w| names(w)).collect();
    let title_shared = title_naming.iter().filter(|w| found_in(w, script)).count();
    if script_naming <= 2 && title_shared * 2 < title_naming.len() {
        return 0.0;
    }
    // Most of the script's name should be in the title; extra words in the title (the site's
    // name, tags) count for less.
    0.75 * (have / total) + 0.25 * (title_have / title_total)
}

/// How much of a video's title a longer text (a forum post describing a scene) has, weighted
/// as `score` weighs words, from 0 to 1. Zero unless the text has at least two of the title's
/// words that name the video.
pub fn covered(title: &HashSet<String>, text: &HashSet<String>) -> f64 {
    let (mut naming, mut have, mut total) = (0, 0.0, 0.0);
    for word in title {
        let w = weight(word);
        total += w;
        if found_in(word, text) {
            have += w;
            naming += usize::from(names(word));
        }
    }
    if naming < 2 || total == 0.0 {
        return 0.0;
    }
    have / total
}

/// How many of the title's words that name the video `text` has.
pub fn naming_shared(title: &HashSet<String>, text: &HashSet<String>) -> usize {
    title.iter().filter(|w| names(w) && found_in(w, text)).count()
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
        assert_eq!(score(&words("Doe.funscript"), &words("Jane Doe")), 0.75 + 0.25 / 2.0);
        assert_eq!(score(&words("Doe.funscript"), &words("Jane Doe at home")), 0.0, "one name says nothing of which of her scenes");
    }

    #[test]
    fn nothing_matches_an_empty_title() {
        let script = words("Jane Doe - Morning Swim.funscript");
        assert_eq!(best("", [(&script, ())]), None);
        assert_eq!(best("1080p HD", [(&script, ())]), None);
    }

    #[test]
    fn the_same_scene_titled_by_two_sites_matches() {
        let pornhub = words("Step Sis - Lana Rhoades Big Ass Bouncing On My Cock S5:E2");
        let xvideos = "Lana Rhodes - Stepsister bounces her big ass on my cock - XVIDEOS.COM";
        let found = best(xvideos, [(&pornhub, ())]);
        assert!(found.is_some(), "one slip in a name, another spelling of stepsis, another ending");
        let script = words("BrattySis - Lana Rhoades - Big Ass Bouncing On My Cock.funscript");
        assert!(best(xvideos, [(&script, ())]).is_some());
    }

    #[test]
    fn spellings_fold_to_one_word() {
        assert_eq!(words("StepSis"), words("Step Sis"));
        assert_eq!(words("Step Sister"), set(&["stepsis"]));
        assert_eq!(words("Rhoadés"), set(&["rhoades"]));
        assert!(same_word("rhoades", "rhodes"));
        assert!(same_word("bouncing", "bounces"));
        assert!(!same_word("s5", "s6"), "episode codes must be equal");
        assert!(!same_word("anna", "anne"), "short words must be equal");
    }

    #[test]
    fn another_scene_with_the_same_performer_does_not_match() {
        let script = words("Lana Rhoades - Pool Party Threesome.funscript");
        assert_eq!(best("Step Sis - Lana Rhoades Big Ass Bouncing On My Cock S5:E2", [(&script, ())]), None);
    }

    #[test]
    fn a_name_alone_does_not_fit_every_scene_of_that_performer() {
        let name = words("Skylar Vox");
        for title in ["Skylar Vox: The Lingerie Tease That Led to Bliss", "PAWG Skylar Vox Banged By Big Black Cock", "Busty Stripper Skylar Vox Takes Her Boss' BBC"] {
            assert_eq!(score(&name, &words(title)), 0.0, "{title}");
        }
        assert!(score(&name, &words("Skylar Vox - Pornhub.com")) > GOOD_ENOUGH, "a title that is only her name");
    }

    #[test]
    fn common_words_alone_are_not_a_match() {
        let script = words("Jane Doe - Big Ass Stepsis Fucked Hard.funscript");
        assert_eq!(best("Big ass stepsis fucked hard by her stepbro", [(&script, ())]), None);
    }
}
