#[path = "../support/mod.rs"]
mod support;

mod audit;
#[cfg(unix)]
mod bootstrap;
mod catalog_web_vectors;
mod cli;
mod command_links;
mod dependencies;
mod dependency_cli;
mod direct_packages;
mod discovery;
mod event_catalogs;
mod exact_catalog;
mod fact_attestations;
mod feedback;
#[cfg(unix)]
mod grouped_sources;
mod hashtree_transport;
mod incremental_publish;
mod install_progress;
mod late_relays;
mod lifecycle;
mod lookup_stream;
#[cfg(target_os = "linux")]
mod omarchy_menu;
mod package_heads;
mod payload_download;
mod publication_outbox;
mod publish;
#[cfg(unix)]
mod repair_publication;
mod search_stream;
mod security_and_perf;
mod silent_relay;
mod social_persistence;
mod social_policy;
mod source_build;
#[cfg(unix)]
mod source_publication;
mod two_user_discovery;
