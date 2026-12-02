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
