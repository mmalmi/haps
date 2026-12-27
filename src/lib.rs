pub mod aliases;
pub mod android_catalog;
pub mod artwork;
pub mod audit;
pub mod bootstrap;
pub mod build;
mod cdn;
pub mod comments;
pub mod dependencies;
pub mod desktop;
pub mod discovery;
pub mod event_catalog;
pub mod feedback;
pub mod helpers;
pub mod index_reader;
pub mod init;
pub mod install;
pub mod launch;
mod listing_artwork;
pub mod lookup;
pub mod model;
pub mod package_head;
pub mod profile;
pub mod progress;
mod publication;
pub mod repository;
pub mod security;
mod source_publication;
pub mod store;
pub mod transport;
pub mod trust;
pub mod update_policy;

pub mod release;

pub mod links;

static VERBOSE_DIAGNOSTICS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn set_verbose_diagnostics(enabled: bool) {
    VERBOSE_DIAGNOSTICS.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

pub fn verbose_diagnostics() -> bool {
    VERBOSE_DIAGNOSTICS.load(std::sync::atomic::Ordering::Relaxed)
        || std::env::var("HAPS_VERBOSE").is_ok_and(|value| {
            !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
        })
}
