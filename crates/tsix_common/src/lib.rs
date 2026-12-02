//! Shared helpers for TSIX programs and services. Platform work (Phase 2) adds
//! hook-aware token transfers and the mint registry here.

pub const CRATE_NAME: &str = "tsix_common";

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_is_stable() {
        assert_eq!(super::CRATE_NAME, "tsix_common");
    }
}
