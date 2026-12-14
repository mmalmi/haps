//! Multi-relay + FIPS P2P Nostr catalog transport backed by `nostr-pubsub`.
//!
//! All events remain untrusted transport until verified by `nostr-pubsub` and `android_catalog`.
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use async_trait::async_trait;
use fips_core::{
    FipsEndpoint, PeerIdentity,
    config::{RoutingMode, TransportInstances, WebSocketConfig},
};
use nostr::{Event, Filter, Keys, Kind, ToBech32};
use nostr_pubsub::{
    EventBus, EventPolicyContext, EventRetentionPolicy, EventSource, EventSourceKind, FileEventBus,
    InMemoryEventBus, NostrEventSubscriber, NostrEventSubscription, NostrPubsubRouter,
    PolicyDecision, PublishReport, PubsubError, PubsubPolicy, QueryOptions, QueryReport,
    RoutedQueryOptions, RouterQuerySource, SourcePolicyContext, SourceRoute, VerifiedEvent,
};
use nostr_pubsub_fips::{FipsPubsubClient, FipsPubsubClientOptions};
use nostr_pubsub_relay::RelayEventBus;
use nostr_sdk::{Client, ClientOptions, RelayStatus};
use serde_json::{Value, json};
use tokio::{
    runtime::{Builder, Runtime},
    sync::{oneshot, watch},
    task::JoinHandle,
};

const CATALOG_CACHE_MAX_EVENTS: usize = 2048;
const FIPS_DISCOVERY_SCOPE: &str = "iris-app-store-v1";
const FIPS_QUERY_TIMEOUT: Duration = Duration::from_millis(800);
const FIPS_CONNECT_GRACE_SECS: u64 = 15;
const RELAY_STARTUP_GRACE_SECS: u64 = 3;
const INITIAL_RELAY_TIMEOUT: Duration = Duration::from_millis(2500);
const CONNECTED_RELAY_TIMEOUT: Duration = Duration::from_millis(2500);
const DISCONNECTED_RELAY_TIMEOUT: Duration = Duration::from_millis(500);
const RELAY_SETTLE_GRACE: Duration = Duration::from_millis(450);
const RELAY_SETTLE_MIN_SOURCES: usize = 2;
const MAX_GOSSIP_PER_QUERY: usize = 16;
const FEATURED_PUBLISHER_NPUB: &str =
    "npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm";

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static TRANSPORT: OnceLock<Mutex<Option<Arc<CatalogTransport>>>> = OnceLock::new();

fn runtime() -> Result<&'static Runtime, String> {
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let built = Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("hapstore-pubsub")
        .build()
        .map_err(|e| format!("Failed to start pubsub runtime: {e}"))?;
    let _ = RUNTIME.set(built);
    RUNTIME
        .get()
        .ok_or_else(|| "Pubsub runtime unavailable".to_string())
}

fn transport_slot() -> &'static Mutex<Option<Arc<CatalogTransport>>> {
    TRANSPORT.get_or_init(|| Mutex::new(None))
}

fn allowed_kind(kind: Kind) -> bool {
    matches!(kind.as_u16(), 0 | 3 | 10_000 | 3063 | 30063 | 32267)
}

fn cacheable_kind(kind: Kind) -> bool {
    matches!(kind.as_u16(), 0 | 3063 | 30063 | 32267)
}

fn supports_nip50_search(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("relay.zapstore.dev")
        || lower.contains("relay.ditto.pub")
        || lower.contains("relay.snort.social")
}

struct CatalogPolicy;

#[async_trait]
impl PubsubPolicy for CatalogPolicy {
    async fn check_event(
        &self,
        context: EventPolicyContext<'_>,
    ) -> nostr_pubsub::Result<PolicyDecision> {
        if allowed_kind(context.event.as_event().kind) {
            Ok(PolicyDecision::allow_with_priority(0))
        } else {
            Ok(PolicyDecision::drop("unsupported catalog kind"))
        }
    }

    async fn check_source(
        &self,
        _context: SourcePolicyContext<'_>,
    ) -> nostr_pubsub::Result<PolicyDecision> {
        Ok(PolicyDecision::allow_with_priority(0))
    }
}

struct QueryAdapter {
    inner: Arc<dyn EventBus>,
    supports_search: bool,
    timeout: Duration,
}

#[async_trait]
impl EventBus for QueryAdapter {
    async fn publish(
        &self,
        event: VerifiedEvent,
        source: EventSource,
    ) -> nostr_pubsub::Result<PublishReport> {
        self.inner.publish(event, source).await
    }

    async fn query(
        &self,
        filters: Vec<Filter>,
        options: QueryOptions,
    ) -> nostr_pubsub::Result<QueryReport> {
        let adjusted: Vec<Filter> = if self.supports_search {
            filters
        } else {
            filters
                .into_iter()
                .map(|mut filter| {
                    if filter.search.is_some() {
                        filter.search = None;
                        // Broaden non-NIP-50 reads slightly so client-side term matching finds hits.
                        filter.limit = Some(filter.limit.unwrap_or(64).clamp(64, 128));
                    }
                    filter
                })
                .collect()
        };
        if adjusted.len() <= 1 {
            return tokio::time::timeout(self.timeout, self.inner.query(adjusted, options))
                .await
                .map_err(|_| PubsubError::Storage("source query timed out".to_string()))?;
        }
        // Run multiple filters concurrently so RelayEventBus never waits serially per filter.
        let mut set = tokio::task::JoinSet::new();
        for filter in adjusted {
            let inner = Arc::clone(&self.inner);
            let timeout = self.timeout;
            set.spawn(async move {
                tokio::time::timeout(timeout, inner.query(vec![filter], options))
                    .await
                    .map_err(|_| PubsubError::Storage("source query timed out".to_string()))?
            });
        }
        let mut events = Vec::new();
        let mut seen = HashSet::new();
        let mut any_ok = false;
        let mut last_err = None;
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok(Ok(report)) => {
                    any_ok = true;
                    for item in report.events {
                        if seen.insert(item.event.as_event().id) {
                            events.push(item);
                        }
                    }
                }
                Ok(Err(err)) => last_err = Some(err),
                Err(_) => {}
            }
        }
        if !any_ok {
            return Err(
                last_err.unwrap_or_else(|| PubsubError::Storage("source query failed".to_string()))
            );
        }
        Ok(QueryReport { events })
    }
}

#[async_trait]
trait FipsHandle: Send + Sync {
    fn bus(&self) -> Arc<dyn EventBus>;
    fn connected_peer_count(&self) -> usize;
    async fn shutdown(&self);
}

struct LiveFipsHandle {
    client: Arc<FipsPubsubClient>,
    endpoint: Arc<FipsEndpoint>,
    subscription: tokio::sync::Mutex<Option<Box<dyn NostrEventSubscription>>>,
}

#[async_trait]
impl FipsHandle for LiveFipsHandle {
    fn bus(&self) -> Arc<dyn EventBus> {
        Arc::clone(&self.client) as Arc<dyn EventBus>
    }

    fn connected_peer_count(&self) -> usize {
        self.client.connected_peer_count().unwrap_or(0)
    }

    async fn shutdown(&self) {
        if let Some(subscription) = self.subscription.lock().await.take() {
            let _ = subscription.close().await;
        }
        self.client.shutdown_shared().await;
        let _ = self.endpoint.shutdown().await;
    }
}

type FipsStartFuture = Pin<Box<dyn Future<Output = Result<Arc<dyn FipsHandle>, String>> + Send>>;
type FipsStarter = Arc<dyn Fn(Vec<String>, Arc<dyn EventBus>) -> FipsStartFuture + Send + Sync>;

#[derive(Clone)]
enum FipsReadiness {
    Disabled,
    Paused,
    Starting,
    Ready(Arc<dyn FipsHandle>),
    Failed(String),
}

struct LifecycleState {
    paused: bool,
    generation: u64,
    fips_cancel: Option<oneshot::Sender<()>>,
    fips_task: Option<JoinHandle<()>>,
}

pub struct CatalogTransport {
    started_at: Mutex<Instant>,
    cache: Arc<dyn EventBus>,
    client: Option<Client>,
    relays: Vec<(String, Arc<RelayEventBus>)>,
    fips_seeds: Vec<String>,
    fips_starter: FipsStarter,
    fips_gate: Arc<Mutex<u64>>,
    fips_watch: watch::Sender<FipsReadiness>,
    paused: AtomicBool,
    lifecycle: tokio::sync::Mutex<LifecycleState>,
}

async fn wait_for_fips_handle(
    mut rx: watch::Receiver<FipsReadiness>,
    wait_budget: Duration,
) -> Option<Arc<dyn FipsHandle>> {
    {
        let current = rx.borrow();
        match &*current {
            FipsReadiness::Ready(handle) => return Some(Arc::clone(handle)),
            FipsReadiness::Disabled | FipsReadiness::Paused | FipsReadiness::Failed(_) => {
                return None;
            }
            FipsReadiness::Starting => {}
        }
    }
    if wait_budget.is_zero() {
        return None;
    }
    let waited = tokio::time::timeout(
        wait_budget,
        rx.wait_for(|state| !matches!(state, FipsReadiness::Starting)),
    )
    .await;
    match waited {
        Ok(Ok(state)) => match &*state {
            FipsReadiness::Ready(handle) => Some(Arc::clone(handle)),
            _ => None,
        },
        _ => None,
    }
}

impl CatalogTransport {
    async fn start(
        relays: Vec<String>,
        fips_seeds: Vec<String>,
        cache_dir: Option<PathBuf>,
    ) -> Result<Arc<Self>, String> {
        Self::start_with_fips_starter(
            relays,
            fips_seeds,
            cache_dir,
            Arc::new(|seeds, cache| Box::pin(start_fips_pubsub_handle(seeds, cache))),
        )
        .await
    }

    async fn start_with_fips_starter(
        relays: Vec<String>,
        fips_seeds: Vec<String>,
        cache_dir: Option<PathBuf>,
        fips_starter: FipsStarter,
    ) -> Result<Arc<Self>, String> {
        let retention = EventRetentionPolicy::new(
            CATALOG_CACHE_MAX_EVENTS,
            vec![Filter::new().kinds([
                Kind::Custom(32267),
                Kind::Custom(30063),
                Kind::Custom(3063),
                Kind::Metadata,
            ])],
        );
        let cache: Arc<dyn EventBus> = match cache_dir {
            Some(dir) => {
                let path = dir.join("nostr-pubsub-catalog.jsonl");
                match FileEventBus::open(path, retention).await {
                    Ok(store) => Arc::new(store),
                    Err(_) => Arc::new(InMemoryEventBus::with_policy(Arc::new(CatalogPolicy))),
                }
            }
            None => Arc::new(InMemoryEventBus::with_policy(Arc::new(CatalogPolicy))),
        };

        let normalized_relays: Vec<String> = relays
            .into_iter()
            .map(|url| url.trim().to_string())
            .filter(|url| url.starts_with("wss://") || url.starts_with("ws://"))
            .collect();

        let (client, relay_buses) = if normalized_relays.is_empty() {
            (None, Vec::new())
        } else {
            let shared = Client::builder()
                .signer(Keys::generate())
                .opts(
                    ClientOptions::new()
                        .automatic_authentication(false)
                        .verify_subscriptions(true),
                )
                .build();
            let mut buses = Vec::with_capacity(normalized_relays.len());
            for url in &normalized_relays {
                if shared.add_relay(url.as_str()).await.is_ok()
                    && let Ok(bus) = RelayEventBus::with_client(
                        shared.clone(),
                        [url.clone()],
                        CONNECTED_RELAY_TIMEOUT,
                    )
                    .await
                {
                    buses.push((url.clone(), Arc::new(bus)));
                }
            }
            shared.connect().await;
            (Some(shared), buses)
        };

        let normalized_seeds: Vec<String> = fips_seeds
            .into_iter()
            .map(|url| url.trim().to_string())
            .filter(|url| url.starts_with("wss://") || url.starts_with("ws://"))
            .collect();

        let initial_fips = if normalized_seeds.is_empty() {
            FipsReadiness::Disabled
        } else {
            FipsReadiness::Starting
        };
        let (fips_watch, _initial_rx) = watch::channel(initial_fips);

        let transport = Arc::new(Self {
            started_at: Mutex::new(Instant::now()),
            cache: Arc::clone(&cache),
            client,
            relays: relay_buses,
            fips_seeds: normalized_seeds,
            fips_starter,
            fips_gate: Arc::new(Mutex::new(0)),
            fips_watch,
            paused: AtomicBool::new(false),
            lifecycle: tokio::sync::Mutex::new(LifecycleState {
                paused: false,
                generation: 0,
                fips_cancel: None,
                fips_task: None,
            }),
        });

        {
            let mut state = transport.lifecycle.lock().await;
            transport.spawn_fips_startup(&mut state);
        }

        Ok(transport)
    }

    fn spawn_fips_startup(&self, state: &mut LifecycleState) {
        if self.fips_seeds.is_empty() {
            let _ = self.fips_watch.send_replace(FipsReadiness::Disabled);
            return;
        }
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        {
            let mut gate = self.fips_gate.lock().unwrap_or_else(|e| e.into_inner());
            *gate = generation;
            let _ = self.fips_watch.send_replace(FipsReadiness::Starting);
        }

        let (cancel_tx, cancel_rx) = oneshot::channel();
        let seeds = self.fips_seeds.clone();
        let cache = Arc::clone(&self.cache);
        let starter = Arc::clone(&self.fips_starter);
        let fips_gate = Arc::clone(&self.fips_gate);
        let fips_watch = self.fips_watch.clone();

        let task = tokio::spawn(async move {
            let started = tokio::select! {
                biased;
                _ = cancel_rx => None,
                result = starter(seeds, cache) => Some(result),
            };
            let Some(result) = started else {
                return;
            };
            match result {
                Ok(handle) => {
                    let accepted = {
                        let gate = fips_gate.lock().unwrap_or_else(|e| e.into_inner());
                        if *gate == generation {
                            let _ =
                                fips_watch.send_replace(FipsReadiness::Ready(Arc::clone(&handle)));
                            true
                        } else {
                            false
                        }
                    };
                    if !accepted {
                        handle.shutdown().await;
                    }
                }
                Err(err) => {
                    let gate = fips_gate.lock().unwrap_or_else(|e| e.into_inner());
                    if *gate == generation {
                        let _ = fips_watch.send_replace(FipsReadiness::Failed(err));
                    }
                }
            }
        });
        state.fips_cancel = Some(cancel_tx);
        state.fips_task = Some(task);
    }

    pub async fn pause(&self) {
        let mut state = self.lifecycle.lock().await;
        if state.paused {
            return;
        }
        state.paused = true;
        self.paused.store(true, Ordering::SeqCst);

        let existing_handle = {
            let mut gate = self.fips_gate.lock().unwrap_or_else(|e| e.into_inner());
            state.generation = state.generation.wrapping_add(1);
            *gate = state.generation;
            let next_state = if self.fips_seeds.is_empty() {
                FipsReadiness::Disabled
            } else {
                FipsReadiness::Paused
            };
            match self.fips_watch.send_replace(next_state) {
                FipsReadiness::Ready(handle) => Some(handle),
                _ => None,
            }
        };

        if let Some(cancel) = state.fips_cancel.take() {
            let _ = cancel.send(());
        }
        if let Some(task) = state.fips_task.take() {
            let _ = task.await;
        }
        if let Some(handle) = existing_handle {
            handle.shutdown().await;
        }
        if let Some(client) = &self.client {
            client.disconnect().await;
        }
    }

    pub async fn resume(&self) {
        let mut state = self.lifecycle.lock().await;
        if !state.paused {
            return;
        }
        state.paused = false;
        self.paused.store(false, Ordering::SeqCst);
        if let Ok(mut started_at) = self.started_at.lock() {
            *started_at = Instant::now();
        }
        if let Some(client) = &self.client {
            client.connect().await;
        }
        self.spawn_fips_startup(&mut state);
    }

    async fn query(&self, filters: Vec<Filter>, timeout: Duration) -> Result<Vec<Event>, String> {
        // Run each additive dataset router query concurrently and settle shortly after
        // healthy remote sources respond so one unreachable relay never stalls the UI.
        let requested_limit = filters
            .iter()
            .filter_map(|filter| filter.limit)
            .max()
            .unwrap_or(64)
            .clamp(1, 512);
        let merge_limit = requested_limit.saturating_mul(4).clamp(64, 512);
        let hard_deadline = tokio::time::Instant::now() + timeout;

        let mut remote_tasks = tokio::task::JoinSet::new();
        let mut total_remote = 0usize;

        // Query local cache immediately.
        let cache_router = NostrPubsubRouter::new(Arc::new(CatalogPolicy)).with_query_source(
            RouterQuerySource::from_reader(
                SourceRoute::local_index("catalog-cache")
                    .with_dataset("cache")
                    .map_err(|e| e.to_string())?,
                Arc::new(QueryAdapter {
                    inner: Arc::clone(&self.cache),
                    supports_search: false,
                    timeout: Duration::from_secs(2),
                }),
            ),
        );

        let paused = self.paused.load(Ordering::SeqCst);
        let spawn_fips = !paused
            && match &*self.fips_watch.borrow() {
                FipsReadiness::Ready(_) | FipsReadiness::Starting => true,
                FipsReadiness::Failed(_) => self.relays.is_empty(),
                FipsReadiness::Disabled | FipsReadiness::Paused => false,
            };

        if spawn_fips {
            let fips_route = SourceRoute::fips_peer_default("fips-mesh")
                .with_dataset("fips")
                .map_err(|e| e.to_string())?;
            let fips_rx = self.fips_watch.subscribe();
            let wait_budget = timeout.min(FIPS_QUERY_TIMEOUT);
            let f = filters.clone();
            total_remote += 1;
            remote_tasks.spawn(async move {
                let Some(handle) = wait_for_fips_handle(fips_rx, wait_budget).await else {
                    return Err(PubsubError::Storage(
                        "FIPS transport unavailable".to_string(),
                    ));
                };
                let remaining = hard_deadline
                    .saturating_duration_since(tokio::time::Instant::now())
                    .min(FIPS_QUERY_TIMEOUT);
                if remaining.is_zero() {
                    return Err(PubsubError::Storage("FIPS query timed out".to_string()));
                }
                let single = NostrPubsubRouter::new(Arc::new(CatalogPolicy)).with_query_source(
                    RouterQuerySource::from_reader(
                        fips_route,
                        Arc::new(QueryAdapter {
                            inner: handle.bus(),
                            supports_search: false,
                            timeout: remaining,
                        }),
                    ),
                );
                single
                    .query_with_context(
                        f,
                        RoutedQueryOptions {
                            query: QueryOptions {
                                limit: Some(merge_limit),
                            },
                        },
                        None,
                        None,
                    )
                    .await
            });
        }

        if !paused {
            let past_grace = self.started_at.lock().ok().is_some_and(|started_at| {
                started_at.elapsed() >= Duration::from_secs(RELAY_STARTUP_GRACE_SECS)
            });
            for (url, bus) in &self.relays {
                let connected = if let Some(shared) = &self.client {
                    shared
                        .relay(url.as_str())
                        .await
                        .is_ok_and(|relay| relay.status() == RelayStatus::Connected)
                } else {
                    false
                };
                let per_relay_timeout = if connected {
                    timeout.min(CONNECTED_RELAY_TIMEOUT)
                } else if !past_grace {
                    timeout.min(INITIAL_RELAY_TIMEOUT)
                } else {
                    timeout.min(DISCONNECTED_RELAY_TIMEOUT)
                };
                let route = SourceRoute::relay(url.clone())
                    .with_dataset(format!("relay:{url}"))
                    .map_err(|e| e.to_string())?;
                let single = NostrPubsubRouter::new(Arc::new(CatalogPolicy)).with_query_source(
                    RouterQuerySource::from_reader(
                        route,
                        Arc::new(QueryAdapter {
                            inner: Arc::clone(bus) as Arc<dyn EventBus>,
                            supports_search: supports_nip50_search(url),
                            timeout: per_relay_timeout,
                        }),
                    ),
                );
                let f = filters.clone();
                total_remote += 1;
                remote_tasks.spawn(async move {
                    single
                        .query_with_context(
                            f,
                            RoutedQueryOptions {
                                query: QueryOptions {
                                    limit: Some(merge_limit),
                                },
                            },
                            None,
                            None,
                        )
                        .await
                });
            }
        }

        let mut deduped = HashMap::new();
        let mut to_cache = Vec::new();
        if let Ok(cache_report) = cache_router
            .query_with_context(
                filters,
                RoutedQueryOptions {
                    query: QueryOptions {
                        limit: Some(merge_limit),
                    },
                },
                None,
                None,
            )
            .await
        {
            for routed in cache_report.events {
                let event = routed.event.as_event().clone();
                deduped.entry(event.id).or_insert(event);
            }
        }

        let mut completed_remote = 0usize;
        let mut settle_deadline: Option<tokio::time::Instant> = None;
        loop {
            let next_deadline = settle_deadline.map_or(hard_deadline, |d| d.min(hard_deadline));
            let remaining = next_deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, remote_tasks.join_next()).await {
                Ok(Some(Ok(Ok(report)))) => {
                    if report.complete {
                        completed_remote += 1;
                    }
                    for routed in report.events {
                        let event = routed.event.as_event().clone();
                        if deduped.insert(event.id, event.clone()).is_none()
                            && routed.source.kind != EventSourceKind::LocalIndex
                            && cacheable_kind(event.kind)
                        {
                            to_cache.push((routed.event, routed.source));
                        }
                    }
                    if settle_deadline.is_none()
                        && completed_remote >= RELAY_SETTLE_MIN_SOURCES.min(total_remote)
                        && !deduped.is_empty()
                    {
                        settle_deadline = Some(tokio::time::Instant::now() + RELAY_SETTLE_GRACE);
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        remote_tasks.abort_all();

        let any_remote_succeeded = completed_remote > 0;
        if deduped.is_empty() && total_remote > 0 && !any_remote_succeeded {
            return Err(
                "Iris App Store couldn't reach the app store relays. Try again.".to_string(),
            );
        }

        if !to_cache.is_empty() {
            let cache = Arc::clone(&self.cache);
            let fips_for_gossip = self.ready_fips_bus();
            tokio::spawn(async move {
                let mut gossiped = 0usize;
                for (verified, source) in to_cache {
                    let _ = cache.publish(verified.clone(), source.clone()).await;
                    if gossiped < MAX_GOSSIP_PER_QUERY
                        && let Some(bus) = &fips_for_gossip
                        && source.kind != EventSourceKind::FipsEndpoint
                        && matches!(verified.as_event().kind.as_u16(), 32267 | 30063 | 3063)
                    {
                        let _ = bus.publish(verified, source).await;
                        gossiped += 1;
                    }
                }
            });
        }

        let mut events: Vec<Event> = deduped.into_values().collect();
        events.sort_unstable_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(events)
    }

    fn ready_fips_bus(&self) -> Option<Arc<dyn EventBus>> {
        match &*self.fips_watch.borrow() {
            FipsReadiness::Ready(handle) => Some(handle.bus()),
            _ => None,
        }
    }

    async fn status(&self) -> Value {
        let paused = self.paused.load(Ordering::SeqCst);
        let mut connected_relays = 0usize;
        if !paused && let Some(shared) = &self.client {
            for (url, _) in &self.relays {
                if shared
                    .relay(url.as_str())
                    .await
                    .is_ok_and(|relay| relay.status() == RelayStatus::Connected)
                {
                    connected_relays += 1;
                }
            }
        }
        let (fips_state, fips_peers) = match &*self.fips_watch.borrow() {
            FipsReadiness::Disabled => ("disabled".to_string(), 0usize),
            FipsReadiness::Paused => ("paused".to_string(), 0usize),
            FipsReadiness::Starting => ("starting".to_string(), 0usize),
            FipsReadiness::Ready(handle) => ("ready".to_string(), handle.connected_peer_count()),
            FipsReadiness::Failed(err) => (format!("failed: {err}"), 0usize),
        };
        json!({
            "paused": paused,
            "relaysConfigured": self.relays.len(),
            "relaysConnected": connected_relays,
            "fipsSeeds": self.fips_seeds.len(),
            "fipsState": fips_state,
            "fipsPeers": fips_peers,
        })
    }
}

async fn start_fips_pubsub_handle(
    seed_urls: Vec<String>,
    cache: Arc<dyn EventBus>,
) -> Result<Arc<dyn FipsHandle>, String> {
    let (client, endpoint, subscription) = start_fips_pubsub(seed_urls, cache).await?;
    Ok(Arc::new(LiveFipsHandle {
        client,
        endpoint,
        subscription: tokio::sync::Mutex::new(subscription),
    }))
}

async fn start_fips_pubsub(
    seed_urls: Vec<String>,
    cache: Arc<dyn EventBus>,
) -> Result<
    (
        Arc<FipsPubsubClient>,
        Arc<FipsEndpoint>,
        Option<Box<dyn NostrEventSubscription>>,
    ),
    String,
> {
    let mut config = fips_core::Config::new();
    config.node.control.enabled = false;
    config.node.discovery.nostr.enabled = false;
    config.node.discovery.nostr.advertise = false;
    config.node.strict_client_only = true;
    config.node.routing.mode = RoutingMode::ReplyLearned;
    config.transports.websocket = TransportInstances::Single(WebSocketConfig {
        seed_urls,
        ..WebSocketConfig::default()
    });

    let nsec = Keys::generate()
        .secret_key()
        .to_bech32()
        .map_err(|e| format!("Failed to generate FIPS identity: {e}"))?;

    let endpoint = tokio::time::timeout(
        Duration::from_secs(FIPS_CONNECT_GRACE_SECS),
        FipsEndpoint::builder()
            .config(config)
            .identity_nsec(nsec)
            .discovery_scope(FIPS_DISCOVERY_SCOPE)
            .local_rendezvous()
            .without_system_tun()
            .bind(),
    )
    .await
    .map_err(|_| "FIPS endpoint bind timed out".to_string())?
    .map_err(|e| format!("FIPS endpoint bind failed: {e}"))?;

    let routed_peers = PeerIdentity::from_npub(FEATURED_PUBLISHER_NPUB)
        .map(|peer| vec![peer])
        .unwrap_or_default();

    let options = FipsPubsubClientOptions {
        query_timeout: FIPS_QUERY_TIMEOUT,
        max_connected_peers: 16,
        max_active_subscriptions: 16,
        max_replay_events: 64,
        routed_peers,
        ..FipsPubsubClientOptions::default()
    };

    let endpoint = Arc::new(endpoint);
    let client = Arc::new(
        FipsPubsubClient::start(Arc::clone(&endpoint), options)
            .await
            .map_err(|e| format!("FIPS pubsub start failed: {e}"))?,
    );
    let _ = client.set_replay_source(Some(Arc::clone(&cache)));

    // Subscribe to public catalog/release/asset events from FIPS peers so incoming
    // verified events warm our local replay cache automatically.
    let cache_for_sub = Arc::clone(&cache);
    let sub_filters =
        vec![Filter::new().kinds([Kind::Custom(32267), Kind::Custom(30063), Kind::Custom(3063)])];
    let subscription = NostrEventSubscriber::subscribe(
        client.as_ref(),
        sub_filters,
        Arc::new(move |incoming| {
            if cacheable_kind(incoming.event.as_event().kind) {
                let cache = Arc::clone(&cache_for_sub);
                let event = incoming.event;
                let source = incoming.source;
                tokio::spawn(async move {
                    let _ = cache.publish(event, source).await;
                });
            }
        }),
    )
    .await
    .ok();

    Ok((client, endpoint, subscription))
}

pub fn init_transport(
    relays: Vec<String>,
    fips_seeds: Vec<String>,
    cache_dir: Option<PathBuf>,
) -> Result<(), String> {
    let rt = runtime()?;
    let built = rt.block_on(CatalogTransport::start(relays, fips_seeds, cache_dir))?;
    let previous = {
        let mut guard = transport_slot()
            .lock()
            .map_err(|_| "Transport lock poisoned".to_string())?;
        guard.replace(built)
    };
    if let Some(previous) = previous {
        rt.block_on(previous.pause());
    }
    Ok(())
}

pub fn pause_transport() -> Result<(), String> {
    let transport = {
        let guard = transport_slot()
            .lock()
            .map_err(|_| "Transport lock poisoned".to_string())?;
        guard.as_ref().cloned()
    };
    let Some(transport) = transport else {
        return Ok(());
    };
    let rt = runtime()?;
    rt.block_on(transport.pause());
    Ok(())
}

pub fn resume_transport() -> Result<(), String> {
    let transport = {
        let guard = transport_slot()
            .lock()
            .map_err(|_| "Transport lock poisoned".to_string())?;
        guard.as_ref().cloned()
    };
    let Some(transport) = transport else {
        return Ok(());
    };
    let rt = runtime()?;
    rt.block_on(transport.resume());
    Ok(())
}

pub fn query_json(filters_json: &str, timeout_ms: u64) -> Result<String, String> {
    let transport = {
        let guard = transport_slot()
            .lock()
            .map_err(|_| "Transport lock poisoned".to_string())?;
        guard
            .as_ref()
            .cloned()
            .ok_or_else(|| "Catalog transport is not initialized".to_string())?
    };
    let filters: Vec<Filter> = serde_json::from_str(filters_json)
        .or_else(|_| serde_json::from_str::<Filter>(filters_json).map(|f| vec![f]))
        .map_err(|e| format!("Invalid Nostr filter JSON: {e}"))?;
    let timeout = Duration::from_millis(timeout_ms.clamp(500, 15_000));
    let rt = runtime()?;
    let events = rt.block_on(transport.query(filters, timeout))?;
    serde_json::to_string(&events).map_err(|e| format!("Failed to encode events: {e}"))
}

pub fn transport_status_json() -> String {
    let transport = transport_slot().lock().ok().and_then(|g| g.clone());
    match (transport, runtime()) {
        (Some(t), Ok(rt)) => rt.block_on(t.status()).to_string(),
        _ => json!({
            "paused": false,
            "relaysConfigured": 0,
            "relaysConnected": 0,
            "fipsSeeds": 0,
            "fipsState": "uninitialized",
            "fipsPeers": 0,
        })
        .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fips_core::config::{PeerAddress, PeerConfig, UdpConfig};
    use nostr::{EventBuilder, Tag};

    fn signed_app(keys: &Keys, package_id: &str, name: &str) -> Event {
        EventBuilder::new(Kind::Custom(32267), format!("{name} on Android"))
            .tags([
                Tag::parse(["d", package_id]).unwrap(),
                Tag::parse(["name", name]).unwrap(),
                Tag::parse(["f", "android-arm64-v8a"]).unwrap(),
            ])
            .sign_with_keys(keys)
            .unwrap()
    }

    struct FailingBus;

    #[async_trait]
    impl EventBus for FailingBus {
        async fn publish(
            &self,
            _event: VerifiedEvent,
            _source: EventSource,
        ) -> nostr_pubsub::Result<PublishReport> {
            Err(PubsubError::Storage("offline".into()))
        }

        async fn query(
            &self,
            _filters: Vec<Filter>,
            _options: QueryOptions,
        ) -> nostr_pubsub::Result<QueryReport> {
            Err(PubsubError::Storage("offline".into()))
        }
    }

    #[tokio::test]
    async fn router_merges_additive_sources_strips_search_and_tolerates_offline_source() {
        let publisher = Keys::generate();
        let market = signed_app(&publisher, "to.iris.market", "Iris Market");
        let store = signed_app(&publisher, "to.iris.hapstore", "Iris App Store");

        let iris_bus = Arc::new(InMemoryEventBus::new());
        iris_bus
            .publish(
                VerifiedEvent::try_from(market.clone()).unwrap(),
                EventSource::relay("wss://temp.iris.to"),
            )
            .await
            .unwrap();
        let zapstore_bus = Arc::new(InMemoryEventBus::new());
        zapstore_bus
            .publish(
                VerifiedEvent::try_from(store.clone()).unwrap(),
                EventSource::relay("wss://relay.zapstore.dev"),
            )
            .await
            .unwrap();

        let router = NostrPubsubRouter::new(Arc::new(CatalogPolicy))
            .with_query_source(RouterQuerySource::from_reader(
                SourceRoute::relay("wss://temp.iris.to")
                    .with_dataset("relay:temp")
                    .unwrap(),
                Arc::new(QueryAdapter {
                    inner: iris_bus,
                    supports_search: false,
                    timeout: Duration::from_secs(2),
                }),
            ))
            .with_query_source(RouterQuerySource::from_reader(
                SourceRoute::relay("wss://relay.zapstore.dev")
                    .with_dataset("relay:zapstore")
                    .unwrap(),
                Arc::new(QueryAdapter {
                    inner: zapstore_bus,
                    supports_search: false,
                    timeout: Duration::from_secs(2),
                }),
            ))
            .with_query_source(RouterQuerySource::from_reader(
                SourceRoute::relay("wss://nos.lol")
                    .with_dataset("relay:offline")
                    .unwrap(),
                Arc::new(QueryAdapter {
                    inner: Arc::new(FailingBus),
                    supports_search: false,
                    timeout: Duration::from_secs(2),
                }),
            ));

        // Search filter is stripped on non-NIP-50 adapters so candidate apps still return.
        let filter = Filter::new()
            .kind(Kind::Custom(32267))
            .search("market")
            .limit(48);
        let report = router
            .query_with_context(vec![filter], RoutedQueryOptions::default(), None, None)
            .await
            .unwrap();
        let ids: HashSet<_> = report
            .events
            .iter()
            .map(|e| e.event.as_event().id)
            .collect();
        assert!(ids.contains(&market.id));
        assert!(ids.contains(&store.id));
    }

    #[tokio::test]
    async fn fips_p2p_delivers_catalog_event_without_relays() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let server_keys = Keys::generate();
        let client_keys = Keys::generate();
        let publisher = Keys::generate();
        let market = signed_app(&publisher, "to.iris.market", "Iris Market");

        let mut server_cfg = fips_core::Config::new();
        server_cfg.node.control.enabled = false;
        server_cfg.node.discovery.nostr.enabled = false;
        server_cfg.node.discovery.local.enabled = false;
        server_cfg.node.discovery.lan.enabled = false;
        server_cfg.transports.udp = TransportInstances::Single(UdpConfig {
            bind_addr: Some("127.0.0.1:0".to_string()),
            advertise_on_nostr: Some(false),
            accept_connections: Some(true),
            ..UdpConfig::default()
        });
        let server_ep = Arc::new(
            Box::pin(
                FipsEndpoint::builder()
                    .config(server_cfg)
                    .identity_nsec(server_keys.secret_key().to_bech32().unwrap())
                    .without_system_tun()
                    .bind(),
            )
            .await
            .unwrap(),
        );
        let server_udp = server_ep.bound_udp_listen_addrs().await.unwrap()[0];

        let server_cache = Arc::new(InMemoryEventBus::new());
        server_cache
            .publish(
                VerifiedEvent::try_from(market.clone()).unwrap(),
                EventSource::local_index("seed"),
            )
            .await
            .unwrap();
        let server_pubsub = Arc::new(
            FipsPubsubClient::start(
                Arc::clone(&server_ep),
                FipsPubsubClientOptions {
                    max_inbound_routed_peers: 4,
                    ..FipsPubsubClientOptions::default()
                },
            )
            .await
            .unwrap(),
        );
        server_pubsub.set_replay_source(Some(server_cache)).unwrap();

        let mut client_cfg = fips_core::Config::new();
        client_cfg.node.control.enabled = false;
        client_cfg.node.discovery.nostr.enabled = false;
        client_cfg.node.discovery.local.enabled = false;
        client_cfg.node.discovery.lan.enabled = false;
        client_cfg.transports.udp = TransportInstances::Single(UdpConfig {
            bind_addr: Some("127.0.0.1:0".to_string()),
            advertise_on_nostr: Some(false),
            accept_connections: Some(true),
            ..UdpConfig::default()
        });
        client_cfg.peers.push(PeerConfig {
            npub: server_keys.public_key().to_bech32().unwrap(),
            alias: None,
            addresses: vec![PeerAddress::new("udp", server_udp.to_string())],
            connect_policy: fips_core::config::ConnectPolicy::AutoConnect,
            auto_reconnect: true,
            discovery_fallback_transit: false,
        });
        let client_ep = Arc::new(
            Box::pin(
                FipsEndpoint::builder()
                    .config(client_cfg)
                    .identity_nsec(client_keys.secret_key().to_bech32().unwrap())
                    .without_system_tun()
                    .bind(),
            )
            .await
            .unwrap(),
        );
        let client_pubsub = Arc::new(
            FipsPubsubClient::start(
                Arc::clone(&client_ep),
                FipsPubsubClientOptions {
                    query_timeout: Duration::from_millis(1200),
                    ..FipsPubsubClientOptions::default()
                },
            )
            .await
            .unwrap(),
        );

        let deadline = Instant::now() + Duration::from_secs(5);
        while client_pubsub.connected_peer_count().unwrap_or(0) == 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            client_pubsub.connected_peer_count().unwrap_or(0) >= 1,
            "FIPS client failed to connect to local FIPS peer"
        );

        let router = NostrPubsubRouter::new(Arc::new(CatalogPolicy)).with_query_source(
            RouterQuerySource::from_reader(
                SourceRoute::fips_peer_default("fips-mesh")
                    .with_dataset("fips")
                    .unwrap(),
                Arc::new(QueryAdapter {
                    inner: client_pubsub.clone() as Arc<dyn EventBus>,
                    supports_search: false,
                    timeout: Duration::from_secs(2),
                }),
            ),
        );
        let report = router
            .query_with_context(
                vec![Filter::new().kind(Kind::Custom(32267)).limit(10)],
                RoutedQueryOptions::default(),
                None,
                None,
            )
            .await
            .unwrap();
        assert!(
            report
                .events
                .iter()
                .any(|e| e.event.as_event().id == market.id),
            "expected to.iris.market event via FIPS P2P without any relays"
        );

        let _ = client_pubsub.shutdown_shared().await;
        let _ = server_pubsub.shutdown_shared().await;
    }

    struct StubFipsHandle {
        bus: Arc<dyn EventBus>,
        peers: usize,
        shutdowns: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl FipsHandle for StubFipsHandle {
        fn bus(&self) -> Arc<dyn EventBus> {
            Arc::clone(&self.bus)
        }

        fn connected_peer_count(&self) -> usize {
            self.peers
        }

        async fn shutdown(&self) {
            self.shutdowns.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn cold_start_relay_free_query_awaits_fips_readiness_without_polling() {
        let publisher = Keys::generate();
        let market = signed_app(&publisher, "to.iris.market", "Iris Market");
        let fips_bus = Arc::new(InMemoryEventBus::new());
        fips_bus
            .publish(
                VerifiedEvent::try_from(market.clone()).unwrap(),
                EventSource::fips_endpoint("fips-mesh"),
            )
            .await
            .unwrap();

        let gate = Arc::new(tokio::sync::Notify::new());
        let gate_for_starter = Arc::clone(&gate);
        let shutdowns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let shutdowns_for_starter = Arc::clone(&shutdowns);
        let bus_for_starter = Arc::clone(&fips_bus);
        let started_signal = Arc::new(tokio::sync::Notify::new());
        let started_for_starter = Arc::clone(&started_signal);

        let starter: FipsStarter = Arc::new(move |_seeds, _cache| {
            let gate = Arc::clone(&gate_for_starter);
            let started = Arc::clone(&started_for_starter);
            let bus = Arc::clone(&bus_for_starter);
            let shutdowns = Arc::clone(&shutdowns_for_starter);
            Box::pin(async move {
                started.notify_one();
                gate.notified().await;
                Ok(Arc::new(StubFipsHandle {
                    bus,
                    peers: 2,
                    shutdowns,
                }) as Arc<dyn FipsHandle>)
            })
        });

        let transport = CatalogTransport::start_with_fips_starter(
            Vec::new(),
            vec!["wss://fips-seed.invalid/fips".to_string()],
            None,
            starter,
        )
        .await
        .unwrap();

        started_signal.notified().await;
        assert_eq!(transport.status().await["fipsState"], "starting");

        let query_transport = Arc::clone(&transport);
        let query_task = tokio::spawn(async move {
            query_transport
                .query(
                    vec![Filter::new().kind(Kind::Custom(32267)).limit(10)],
                    Duration::from_secs(2),
                )
                .await
        });

        // Yield so query() parks on the watch channel before FIPS becomes ready.
        tokio::task::yield_now().await;
        assert!(
            !query_task.is_finished(),
            "relay-free cold-start query must wait for FIPS readiness instead of failing early"
        );

        gate.notify_one();
        let events = tokio::time::timeout(Duration::from_secs(1), query_task)
            .await
            .expect("query should wake promptly when FIPS becomes ready")
            .unwrap()
            .unwrap();
        assert!(
            events.iter().any(|event| event.id == market.id),
            "expected catalog event from FIPS once readiness signaled"
        );
        assert_eq!(transport.status().await["fipsState"], "ready");
        assert_eq!(transport.status().await["fipsPeers"], 2);

        // Also verify bounded wait when FIPS never completes startup.
        let never_starter: FipsStarter = Arc::new(|_seeds, _cache| {
            Box::pin(
                async move { std::future::pending::<Result<Arc<dyn FipsHandle>, String>>().await },
            )
        });
        let stalled = CatalogTransport::start_with_fips_starter(
            Vec::new(),
            vec!["wss://fips-stalled.invalid/fips".to_string()],
            None,
            never_starter,
        )
        .await
        .unwrap();
        let started_at = Instant::now();
        let err = stalled
            .query(
                vec![Filter::new().kind(Kind::Custom(32267)).limit(10)],
                Duration::from_millis(200),
            )
            .await
            .expect_err("stalled cold-start without cache or relays should fail within bound");
        assert!(!err.is_empty());
        assert!(
            started_at.elapsed() < Duration::from_secs(1),
            "readiness wait must be bounded by timeout.min(FIPS_QUERY_TIMEOUT)"
        );

        transport.pause().await;
        stalled.pause().await;
        assert_eq!(shutdowns.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn lifecycle_pause_and_resume_tears_down_and_restarts_cleanly() {
        let publisher = Keys::generate();
        let initial_app = signed_app(&publisher, "to.iris.first", "First App");
        let resumed_app = signed_app(&publisher, "to.iris.second", "Second App");

        let first_bus = Arc::new(InMemoryEventBus::new());
        first_bus
            .publish(
                VerifiedEvent::try_from(initial_app.clone()).unwrap(),
                EventSource::fips_endpoint("fips-mesh"),
            )
            .await
            .unwrap();
        let second_bus = Arc::new(InMemoryEventBus::new());
        second_bus
            .publish(
                VerifiedEvent::try_from(resumed_app.clone()).unwrap(),
                EventSource::fips_endpoint("fips-mesh"),
            )
            .await
            .unwrap();

        let start_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let shutdown_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let starts_clone = Arc::clone(&start_count);
        let shutdowns_clone = Arc::clone(&shutdown_count);
        let first_clone = Arc::clone(&first_bus);
        let second_clone = Arc::clone(&second_bus);

        let starter: FipsStarter = Arc::new(move |_seeds, _cache| {
            let attempt = starts_clone.fetch_add(1, Ordering::SeqCst);
            let shutdowns = Arc::clone(&shutdowns_clone);
            let bus: Arc<dyn EventBus> = if attempt == 0 {
                Arc::clone(&first_clone) as Arc<dyn EventBus>
            } else {
                Arc::clone(&second_clone) as Arc<dyn EventBus>
            };
            Box::pin(async move {
                Ok(Arc::new(StubFipsHandle {
                    bus,
                    peers: 1,
                    shutdowns,
                }) as Arc<dyn FipsHandle>)
            })
        });

        let transport = CatalogTransport::start_with_fips_starter(
            Vec::new(),
            vec!["wss://fips-lifecycle.invalid/fips".to_string()],
            None,
            starter,
        )
        .await
        .unwrap();

        // First query warms cache and awaits FIPS readiness.
        let first_events = transport
            .query(
                vec![Filter::new().kind(Kind::Custom(32267)).limit(10)],
                Duration::from_secs(2),
            )
            .await
            .unwrap();
        assert!(first_events.iter().any(|e| e.id == initial_app.id));
        assert_eq!(start_count.load(Ordering::SeqCst), 1);

        // Allow background cache write spawned by query() to settle before pausing.
        tokio::task::yield_now().await;

        // Pause tears down FIPS cleanly and is idempotent.
        transport.pause().await;
        transport.pause().await;
        assert_eq!(shutdown_count.load(Ordering::SeqCst), 1);
        let paused_status = transport.status().await;
        assert_eq!(paused_status["paused"], true);
        assert_eq!(paused_status["fipsState"], "paused");
        assert_eq!(paused_status["fipsPeers"], 0);
        assert_eq!(paused_status["relaysConnected"], 0);

        // Query while paused never spawns remote FIPS/relay work, but stays safe.
        let paused_events = transport
            .query(
                vec![Filter::new().kind(Kind::Custom(32267)).limit(10)],
                Duration::from_millis(200),
            )
            .await
            .unwrap();
        assert!(paused_events.iter().all(|e| e.id != resumed_app.id));
        assert_eq!(start_count.load(Ordering::SeqCst), 1);

        // Resume restarts FIPS cleanly and is idempotent.
        transport.resume().await;
        transport.resume().await;
        let resumed_events = transport
            .query(
                vec![Filter::new().kind(Kind::Custom(32267)).limit(10)],
                Duration::from_secs(2),
            )
            .await
            .unwrap();
        assert!(resumed_events.iter().any(|e| e.id == resumed_app.id));
        assert_eq!(start_count.load(Ordering::SeqCst), 2);
        let resumed_status = transport.status().await;
        assert_eq!(resumed_status["paused"], false);
        assert_eq!(resumed_status["fipsState"], "ready");

        // Final pause shuts down the resumed handle.
        transport.pause().await;
        assert_eq!(shutdown_count.load(Ordering::SeqCst), 2);
    }
}
