//! Check the exact catalog a fresh reader can retrieve, without local caches or fallback peers.
use crate::store::{MAX_BLOCK, bounded_body, http_client};
use anyhow::{Context, Result, ensure};
use futures::{StreamExt, stream};
use hashtree_core::{
    Cid, Link, LinkType, decode_tree_node, decrypt_object, decrypt_object_with_expected_size,
    sha256,
};
use reqwest::Url;
use std::collections::HashSet;

pub(crate) fn validate_origin(origin: &Url) -> Result<()> {
    ensure!(
        origin.scheme() == "https"
            && origin.username().is_empty()
            && origin.password().is_none()
            && origin.path() == "/"
            && origin.query().is_none()
            && origin.fragment().is_none(),
        "--verify-cdn requires an HTTPS origin without credentials, path, query or fragment"
    );
    Ok(())
}

async fn read(origin: &Url, link: Link) -> Result<Vec<Link>> {
    let url = origin.join(&format!("{}.bin", hex::encode(link.hash)))?;
    let response = http_client()?.get(url.clone()).send().await?;
    ensure!(
        response.status() == 200,
        "{url} returned HTTP {}",
        response.status()
    );
    let bytes = bounded_body(response, MAX_BLOCK)
        .await
        .with_context(|| format!("reading {url}"))?;
    ensure!(sha256(&bytes) == link.hash, "SHA-256 mismatch at {url}");
    let plain = match link.key {
        Some(key) if !link.link_type.is_tree() && link.size > 0 => {
            decrypt_object_with_expected_size(&bytes, &key, Some(link.size))
                .with_context(|| format!("decrypting {url}"))?
        }
        Some(key) => decrypt_object(&bytes, &key).with_context(|| format!("decrypting {url}"))?,
        None => bytes,
    };
    ensure!(plain.len() <= MAX_BLOCK, "{url} exceeds maximum block size");
    // A catalog blob may itself contain a package tree node. Only the outer links
    // describe the hashes that should exist at this origin.
    if !link.link_type.is_tree() {
        return Ok(Vec::new());
    }
    Ok(decode_tree_node(&plain)
        .with_context(|| format!("invalid catalog node at {url}"))?
        .links)
}

pub(crate) async fn verify(origin: &Url, root: Cid) -> Result<usize> {
    let mut first = Link::new(root.hash).with_link_type(LinkType::Dir);
    first.key = root.key;
    let mut pending = vec![first];
    let mut seen = HashSet::new();
    while !pending.is_empty() {
        let level = std::mem::take(&mut pending);
        let mut reads = stream::iter(
            level
                .into_iter()
                .filter(|link| seen.insert((link.hash, link.link_type.is_tree()))),
        )
        .map(|link| read(origin, link))
        .buffer_unordered(6);
        while let Some(children) = reads.next().await {
            pending.extend(children?);
        }
    }
    Ok(seen.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hashtree_core::{EncryptionMode, TreeNode, encode_tree_node, encrypt_object};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    #[test]
    fn only_https_origins() {
        assert!(validate_origin(&Url::parse("https://cdn.iris.to").unwrap()).is_ok());
        for url in [
            "http://localhost",
            "https://a:b@example.org",
            "https://example.org/a",
            "https://example.org/?q=1",
        ] {
            assert!(validate_origin(&Url::parse(url).unwrap()).is_err());
        }
    }

    #[tokio::test]
    async fn verifies_chk_catalog_and_fails_on_missing_or_corrupt_leaf() -> Result<()> {
        let inner = encode_tree_node(&TreeNode::file(vec![Link::new([1; 32])]))?;
        let (leaf, key) = encrypt_object(&inner, EncryptionMode::ChkV1)?;
        let link = Link::new(sha256(&leaf)).with_key(key).with_name("block");
        let (bytes, key) = encrypt_object(
            &encode_tree_node(&TreeNode::dir(vec![link.clone()]))?,
            EncryptionMode::ChkV1,
        )?;
        let root = Cid {
            hash: sha256(&bytes),
            key: Some(key),
        };
        for (status, body, expected) in [
            (200, leaf.as_slice(), ""),
            (404, &[][..], "HTTP 404"),
            (200, b"wrong", "SHA-256 mismatch"),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let origin = Url::parse(&format!("http://{}/", listener.local_addr()?))?;
            let replies = [
                (root.hash, 200, bytes.clone()),
                (link.hash, status, body.to_vec()),
            ];
            let server = std::thread::spawn(move || {
                for (hash, status, body) in replies {
                    let (mut client, _) = listener.accept().unwrap();
                    let line = BufReader::new(&client).lines().next().unwrap().unwrap();
                    assert!(line.starts_with(&format!("GET /{}.bin ", hex::encode(hash))));
                    write!(
                        client,
                        "HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    )
                    .unwrap();
                    client.write_all(&body).unwrap();
                }
            });
            let result = verify(&origin, root.clone()).await;
            if expected.is_empty() {
                assert_eq!(result?, 2);
            } else {
                let error = result.unwrap_err().to_string();
                assert!(
                    error.contains(expected) && error.contains(&hex::encode(link.hash)),
                    "{error}"
                );
            }
            server.join().unwrap();
        }
        Ok(())
    }
}
