//! One Nostr filter interface for additive Hashtree indexes and relay observations.
use futures::StreamExt;
use nostr::{Event, Filter};
use nostr_pubsub::*;
use nostr_pubsub_relay::RelayEventBus;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

/// Unlike a one-shot relay query, retain the subscription past EOSE. A completed
/// observation is a time bound, not evidence that all matching events exist here.
pub async fn observe(
    bus: &dyn NostrEventSubscriber,
    filters: Vec<Filter>,
    window: Duration,
) -> Result<Vec<Event>> {
    let (sender, mut receiver) = tokio::sync::mpsc::channel(2048);
    let subscription = bus
        .subscribe(
            filters.clone(),
            Arc::new(move |event| {
                let _ = sender.try_send(event.event.into_event());
            }),
        )
        .await?;
    let deadline = tokio::time::sleep(window);
    tokio::pin!(deadline);
    let mut events = BTreeMap::new();
    loop {
        tokio::select! {
            () = &mut deadline => break,
            event = receiver.recv() => match event {
                Some(event) => {
                    if filters.iter().any(|f| f.match_event(&event, Default::default())) {
                        events.insert(event.id, event);
                        if events.len() >= 2048 { break; }
                    }
                }
                None => break,
            }
        }
    }
    subscription.close().await?;
    Ok(events.into_values().collect())
}

/// After all relays but one have answered, the last relay gets this much more
/// time. One silent relay must not hold every lookup until its deadline.
pub const RELAY_SETTLE_GRACE: Duration = Duration::from_secs(1);

type Batches = futures::stream::BoxStream<'static, Result<Vec<Event>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    LocalIndex,
    RemoteIndex,
    Relay,
}

enum QueryItem {
    Events(Vec<Event>),
    Complete(SourceKind),
    Error(SourceKind, PubsubError),
}

/// Merge independent sources. Once all but one have finished, the last one
/// gets `grace` more time, never past `deadline`. Settling only bounds waiting:
/// it is not a proof of absence and every delivered event is still verified.
pub fn settle(sources: Vec<Batches>, grace: Duration, deadline: tokio::time::Instant) -> Batches {
    settle_items(sources, grace, deadline)
}

fn settle_items<T: Send + 'static>(
    sources: Vec<futures::stream::BoxStream<'static, T>>,
    grace: Duration,
    deadline: tokio::time::Instant,
) -> futures::stream::BoxStream<'static, T> {
    enum Item<T> {
        Batch(T),
        Done,
    }
    let total = sources.len();
    let merged = futures::stream::select_all(sources.into_iter().map(|source| {
        source
            .map(Item::Batch)
            .chain(futures::stream::once(async { Item::Done }))
            .boxed()
    }));
    futures::stream::unfold(
        (merged, 0usize, None::<tokio::time::Instant>),
        move |(mut merged, mut finished, mut cutoff)| async move {
            loop {
                let next = match cutoff {
                    Some(cutoff) => tokio::time::timeout_at(cutoff, merged.next()).await.ok()?,
                    None => merged.next().await,
                };
                match next? {
                    Item::Batch(batch) => return Some((batch, (merged, finished, cutoff))),
                    Item::Done => {
                        finished += 1;
                        if total > 1 && finished + 1 == total {
                            cutoff = Some(deadline.min(tokio::time::Instant::now() + grace));
                        }
                    }
                }
            }
        },
    )
    .boxed()
}

/// Independent sources are additive. Consumers can render each verified batch
/// immediately; a source finishing (including EOSE) never proves global absence.
#[derive(Default)]
pub struct Lookup {
    indexes: Vec<(String, Arc<dyn EventBus>, bool)>,
    relay: Option<(Arc<RelayEventBus>, Duration)>,
}
impl Lookup {
    pub fn index(mut self, name: &str, reader: Arc<dyn EventBus>) -> Result<Self> {
        SourceRoute::local_index(name).with_dataset(format!("index:{name}"))?;
        self.indexes.push((name.to_owned(), reader, false));
        Ok(self)
    }
    pub(crate) fn local_index(mut self, name: &str, reader: Arc<dyn EventBus>) -> Result<Self> {
        SourceRoute::local_index(name).with_dataset(format!("index:{name}"))?;
        self.indexes.push((name.to_owned(), reader, true));
        Ok(self)
    }
    pub fn relays(mut self, bus: Arc<RelayEventBus>, window: Duration) -> Result<Self> {
        self.relay = Some((bus, window));
        Ok(self)
    }

    fn query_items(&self, filters: Vec<Filter>) -> futures::stream::BoxStream<'static, QueryItem> {
        let mut streams: Vec<futures::stream::BoxStream<'static, QueryItem>> = Vec::new();
        for (name, reader, is_local) in &self.indexes {
            let name = name.clone();
            let reader = reader.clone();
            let filters = filters.clone();
            let kind = if *is_local {
                SourceKind::LocalIndex
            } else {
                SourceKind::RemoteIndex
            };
            streams.push(
                futures::stream::once(async move {
                    let result = reader
                        .query(filters.clone(), QueryOptions { limit: Some(2048) })
                        .await
                        .map_err(|error| {
                            PubsubError::Storage(format!("event source {name}: {error}"))
                        });
                    match result {
                        Ok(report) => {
                            let events: Vec<_> = report
                                .events
                                .into_iter()
                                .map(|event| event.event.into_event())
                                .filter(|event| {
                                    filters
                                        .iter()
                                        .any(|f| f.match_event(event, Default::default()))
                                })
                                .collect();
                            let mut items = Vec::with_capacity(2);
                            if !events.is_empty() {
                                items.push(QueryItem::Events(events));
                            }
                            items.push(QueryItem::Complete(kind));
                            futures::stream::iter(items).boxed()
                        }
                        Err(error) => {
                            futures::stream::once(async move { QueryItem::Error(kind, error) })
                                .boxed()
                        }
                    }
                })
                .flatten()
                .boxed(),
            );
        }
        if let Some((bus, window)) = &self.relay {
            let bus = bus.clone();
            let window = *window;
            let limit = 2048 * filters.len().max(1);
            streams.push(
                futures::stream::once(async move {
                    // Each relay joins independently within one deadline.
                    // Taking only already-connected relays loses updates from
                    // later connections; the pool's stream setup joins all
                    // relays before delivering any of their events.
                    let deadline = tokio::time::Instant::now() + window;
                    let sources: Vec<_> = bus
                        .client()
                        .relays()
                        .await
                        .into_iter()
                        .map(|(url, relay)| {
                            let per_filter = futures::stream::select_all(filters.iter().map(
                                |filter| {
                                    let (url, relay, filter) =
                                        (url.clone(), relay.clone(), filter.clone());
                                    // One relay's events for one filter, ending at
                                    // genuine EOSE, error, or the deadline.
                                    futures::stream::once(async move {
                                        let response = tokio::time::timeout_at(deadline, async {
                                            // Subscribe before testing state so a
                                            // connection during setup is not missed.
                                            let mut notifications = relay.notifications();
                                            while !relay.is_connected() {
                                                notifications.recv().await.map_err(|error| {
                                                    PubsubError::Storage(format!(
                                                        "relay {url}: {error}"
                                                    ))
                                                })?;
                                            }
                                            let remaining = deadline
                                                .saturating_duration_since(
                                                    tokio::time::Instant::now(),
                                                )
                                                .saturating_add(Duration::from_secs(1));
                                            relay
                                                .stream_events(
                                                    filter.clone(),
                                                    remaining,
                                                    Default::default(),
                                                )
                                                .await
                                                .map_err(|error| {
                                                    PubsubError::Storage(format!(
                                                        "relay {url}: {error}"
                                                    ))
                                                })
                                        })
                                        .await;
                                        match response {
                                            Ok(Ok(events)) => futures::stream::unfold(
                                                (Some(events), url, filter),
                                                move |(mut events, url, filter)| async move {
                                                    let stream = events.as_mut()?;
                                                    match tokio::time::timeout_at(
                                                        deadline,
                                                        stream.next(),
                                                    )
                                                    .await
                                                    {
                                                        Ok(Some(Ok(event))) => {
                                                            let verified =
                                                                VerifiedEvent::try_from(event)
                                                                    .map(|e| e.into_event());
                                                            let batch = verified.map(|event| {
                                                                if filter.match_event(
                                                                    &event,
                                                                    Default::default(),
                                                                ) {
                                                                    vec![event]
                                                                } else {
                                                                    Vec::new()
                                                                }
                                                            });
                                                            Some((batch, (events, url, filter)))
                                                        }
                                                        Ok(Some(Err(error))) => Some((
                                                            Err(PubsubError::Storage(format!(
                                                                "relay {url}: {error}"
                                                            ))),
                                                            (None, url, filter),
                                                        )),
                                                        Ok(None) => None,
                                                        Err(_) => Some((
                                                            Err(PubsubError::Storage(format!(
                                                                "relay {url}: lookup deadline elapsed"
                                                            ))),
                                                            (None, url, filter),
                                                        )),
                                                    }
                                                },
                                            )
                                            .boxed(),
                                            Ok(Err(error)) => {
                                                futures::stream::once(async move { Err(error) })
                                                    .boxed()
                                            }
                                            Err(_) => futures::stream::once(async move {
                                                Err(PubsubError::Storage(format!(
                                                    "relay {url}: lookup deadline elapsed"
                                                )))
                                            })
                                            .boxed(),
                                        }
                                    })
                                    .flatten()
                                    .boxed()
                                },
                            ));
                            futures::stream::unfold(
                                (per_filter, false, false),
                                |(mut per_filter, mut had_error, mut finished)| async move {
                                    if finished {
                                        return None;
                                    }
                                    loop {
                                        match per_filter.next().await {
                                            Some(Ok(events)) => {
                                                if !events.is_empty() {
                                                    return Some((
                                                        QueryItem::Events(events),
                                                        (per_filter, had_error, finished),
                                                    ));
                                                }
                                            }
                                            Some(Err(error)) => {
                                                had_error = true;
                                                return Some((
                                                    QueryItem::Error(SourceKind::Relay, error),
                                                    (per_filter, had_error, finished),
                                                ));
                                            }
                                            None => {
                                                finished = true;
                                                if had_error {
                                                    return None;
                                                }
                                                return Some((
                                                    QueryItem::Complete(SourceKind::Relay),
                                                    (per_filter, had_error, finished),
                                                ));
                                            }
                                        }
                                    }
                                },
                            )
                            .boxed()
                        })
                        .collect();
                    let mut seen = BTreeSet::new();
                    let mut emitted = 0usize;
                    settle_items(sources, RELAY_SETTLE_GRACE, deadline)
                        .filter_map(move |item| {
                            futures::future::ready(match item {
                                QueryItem::Events(events) => {
                                    if emitted >= limit {
                                        return futures::future::ready(None);
                                    }
                                    let events: Vec<_> = events
                                        .into_iter()
                                        .filter(|event| seen.insert(event.id))
                                        .take(limit - emitted)
                                        .collect();
                                    emitted += events.len();
                                    (!events.is_empty()).then_some(QueryItem::Events(events))
                                }
                                other => Some(other),
                            })
                        })
                        .boxed()
                })
                .flatten()
                .boxed(),
            );
        }
        futures::stream::select_all(streams).boxed()
    }

    /// Deliver cache/index batches and relay events as they arrive, without
    /// collecting all relays or waiting out a mandatory observation window.
    pub fn query_updates(
        &self,
        filters: Vec<Filter>,
    ) -> futures::stream::BoxStream<'static, Result<Vec<Event>>> {
        self.query_items(filters)
            .filter_map(|item| {
                futures::future::ready(match item {
                    QueryItem::Events(events) if !events.is_empty() => Some(Ok(events)),
                    QueryItem::Error(_, error) => Some(Err(error)),
                    _ => None,
                })
            })
            .boxed()
    }

    pub async fn query(&self, filters: Vec<Filter>) -> Result<Vec<Event>> {
        Ok(self.query_with_status(filters).await?.0)
    }

    /// Keep useful results, and report whether at least one configured external
    /// source answered cleanly so policy decisions do not fail on one slow relay
    /// while still failing closed when all external sources are unavailable.
    pub(crate) async fn query_with_status(
        &self,
        filters: Vec<Filter>,
    ) -> Result<(Vec<Event>, bool)> {
        let has_remote_indexes = self.indexes.iter().any(|(_, _, is_local)| !*is_local);
        let has_relays = match &self.relay {
            Some((bus, _)) => !bus.client().relays().await.is_empty(),
            None => false,
        };
        let mut updates = self.query_items(filters);
        let mut events = BTreeMap::new();
        let mut warned = false;
        let mut local_err = 0usize;
        let mut remote_index_ok = 0usize;
        let mut relay_ok = 0usize;
        while let Some(item) = updates.next().await {
            match item {
                QueryItem::Events(batch) => {
                    for event in batch {
                        events.insert(event.id, event);
                    }
                }
                QueryItem::Complete(SourceKind::LocalIndex) => {}
                QueryItem::Complete(SourceKind::RemoteIndex) => {
                    remote_index_ok += 1;
                }
                QueryItem::Complete(SourceKind::Relay) => {
                    relay_ok += 1;
                }
                QueryItem::Error(kind, error) => {
                    if kind == SourceKind::LocalIndex {
                        local_err += 1;
                    }
                    if crate::verbose_diagnostics() {
                        eprintln!("Event source unavailable; results may be incomplete: {error}");
                    } else if !warned {
                        warned = true;
                        eprintln!(
                            "Some event sources were unavailable; results may be incomplete."
                        );
                    }
                }
            }
        }
        let available = local_err == 0
            && if has_relays {
                relay_ok > 0
            } else if has_remote_indexes {
                remote_index_ok > 0
            } else {
                true
            };
        Ok((events.into_values().take(2048).collect(), available))
    }
}
