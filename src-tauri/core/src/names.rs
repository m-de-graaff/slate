use rand::seq::SliceRandom;

pub const NAMES: [&str; 12] = [
    "Notes", "Archive", "Workspace", "Drafts", "Reference", "Projects",
    "Reading", "Research", "Personal", "Collection", "Library", "Clippings",
];

pub fn generate() -> String {
    NAMES
        .choose(&mut rand::thread_rng())
        .expect("NAMES is not empty")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_names_come_from_the_neutral_list() {
        for _ in 0..50 {
            assert!(NAMES.contains(&generate().as_str()));
        }
    }
}
