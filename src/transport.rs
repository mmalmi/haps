//! A catalog operation reads one immutable Hashtree directory throughout.
use anyhow::Result;
use hashtree_client::Cid;
use hashtree_client::{Client, ClientConfig, Reference};
use std::{path::Path, time::Duration};
use tokio::sync::OnceCell;

pub struct CatalogTransport {
    client: Client,
    reference: Option<Reference>,
    root: OnceCell<Cid>,
}

impl CatalogTransport {
    pub fn new(location: &str, cache: &Path) -> Result<Self> {
        let mut config = ClientConfig::from_env()?;
        // Allow slow cold connections, but return immediately when a signed
        // root is available. This is a deadline, not an observation window.
        config.resolve_window = Duration::from_secs(10);
        Self::with_config(location, cache, config)
    }

    pub fn with_config(location: &str, cache: &Path, config: ClientConfig) -> Result<Self> {
        let (reference, root) = if let Some(hash) = location.strip_prefix("htree://nhash") {
            let decoded = hashtree_core::nhash_decode(&format!("nhash{hash}"))?;
            (
                None,
                OnceCell::new_with(Some(Cid {
                    hash: decoded.hash,
                    key: decoded.decrypt_key,
                })),
            )
        } else {
            (Some(Reference::parse(location)?), OnceCell::new())
        };
        Ok(Self {
            client: Client::new(config, &cache.join("transport"))?,
            reference,
            root,
        })
    }

    async fn resolve_root(&self) -> Result<&Cid> {
        self.root
            .get_or_try_init(|| {
                // Keep the concurrent resolver state off callers' native stacks.
                Box::pin(
                    self.client
                        .resolve_ready(self.reference.as_ref().expect("unresolved named root")),
                )
            })
            .await
    }

    pub async fn read(&self, path: &str, limit: usize) -> Result<Vec<u8>> {
        let root = self.resolve_root().await?;
        self.client.read_file(root, path, limit).await
    }

    /// Fetch a content-addressed block directly when the catalog root is public
    /// (native unencrypted Hashtree blobs), falling back to `blobs/aa/bb/rest`
    /// for encrypted or legacy directory catalogs.
    pub async fn read_block(&self, hash: &hashtree_core::Hash, limit: usize) -> Result<Vec<u8>> {
        use anyhow::{Context, ensure};
        use hashtree_core::{HashTree, HashTreeConfig, Store, decrypt_object, sha256};

        let root = self.resolve_root().await?;
        let store = self.client.store();
        if root.key.is_none()
            && let Ok(Some(bytes)) = store.get(hash).await
            && bytes.len() <= limit
            && sha256(&bytes) == *hash
        {
            return Ok(bytes);
        }
        let hex = hex::encode(hash);
        let relative = format!("blobs/{}/{}/{}", &hex[..2], &hex[2..4], &hex[4..]);
        let tree = HashTree::new(HashTreeConfig::new(store.clone()));
        let cid = tree
            .resolve(root, &relative)
            .await?
            .context("Hashtree file is missing")?;
        // Public multi-chunk payloads store plaintext `TreeNode` blocks inside
        // `blobs/aa/bb/rest`. Reading via `tree.get` would interpret that inner
        // `TreeNode` as an outer chunk tree instead of returning the raw block.
        // Return the resolved root block directly when its SHA-256 matches the
        // requested block hash, and fall back to `tree.get` only when the outer
        // catalog itself chunked the block (e.g. a >2 MiB CHK ciphertext block).
        if let Some(raw) = store.get(&cid.hash).await? {
            let block = match &cid.key {
                Some(key) => decrypt_object(&raw, key)?,
                None => raw,
            };
            if sha256(&block) == *hash {
                ensure!(block.len() <= limit, "Hashtree block exceeds size limit");
                return Ok(block);
            }
        }
        tree.get(&cid, Some(limit as u64))
            .await?
            .context("Hashtree file is unavailable")
    }
}
