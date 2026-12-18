pub use cocktail_shared::sevenz::is_supported_name;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_common_pack_names() {
        assert!(is_supported_name("server.7z"));
        assert!(is_supported_name("pack.TAR.GZ"));
        assert!(!is_supported_name("notes.txt"));
    }
}
