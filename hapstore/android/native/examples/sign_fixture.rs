//! Sign an ephemeral local acceptance catalog. The caller supplies unsigned test events on stdin.
use nostr::{EventBuilder, Keys, Kind, Tag};
use serde::Deserialize;

#[derive(Deserialize)]
struct Template {
    kind: u16,
    tags: Vec<Vec<String>>,
    content: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let events: Vec<Template> = serde_json::from_reader(std::io::stdin().lock())?;
    let keys = Keys::generate();
    let mut signed = Vec::new();
    for template in events {
        // The release's exact asset ID is only known after the fixture asset was signed.
        let mut tags = Vec::new();
        for mut fields in template.tags {
            if fields[0] == "e" {
                fields[1] = signed.last().map(|e: &nostr::Event| e.id.to_hex()).unwrap();
            }
            tags.push(Tag::parse(fields)?);
        }
        let event = EventBuilder::new(Kind::from(template.kind), template.content)
            .tags(tags)
            .sign_with_keys(&keys)?;
        signed.push(event);
    }
    serde_json::to_writer(std::io::stdout().lock(), &signed)?;
    Ok(())
}
