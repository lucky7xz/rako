//! drako's platform_helper_test.go: decoding a deck for a platform chain.

use crate::lair::bootstrap::shipped_files;
use crate::profile::{self, File};
use crate::registry::{self, PLATFORM};

/// The chain host would hand the loader for target (drako's pinPlatform).
pub(super) fn chain(target: &str) -> Vec<String> {
    registry::chain(PLATFORM, target)
}

/// Keys as given, most specific first (drako's pinPlatformChain).
pub(super) fn keys(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| k.to_string()).collect()
}

/// Decodes raw for the chain; a TOML error or a problem fails the test.
pub(super) fn decode_on(raw: &[u8], chain: &[String]) -> File {
    match profile::decode(raw, chain) {
        Ok((pf, problems)) if problems.is_empty() => pf,
        Ok((_, problems)) => panic!("{chain:?}: {problems:?}"),
        Err(e) => panic!("{chain:?}: {e}"),
    }
}

/// The shipped file at rel ("core.profile.toml", "inventory/ssh-101.profile.toml").
pub(super) fn shipped(rel: &str) -> &'static [u8] {
    shipped_files().find(|(r, _)| *r == rel).map(|(_, c)| c).unwrap_or_else(|| panic!("{rel} is not shipped"))
}
