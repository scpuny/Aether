use crate::error::{AetherError, Result};
use crate::model::MagnetInfo;
use url::Url;

/// Parse a BitTorrent magnet URI. This is the metadata layer for a future
/// BitTorrent engine plugin; no peer-to-peer transfer is bundled by default.
pub fn parse_magnet(raw_url: &str) -> Result<MagnetInfo> {
    let url = Url::parse(raw_url)?;
    if url.scheme() != "magnet" {
        return Err(AetherError::InvalidUrl("not a magnet URI".to_string()));
    }
    let mut info_hash = None;
    let mut display_name = None;
    let mut trackers = Vec::new();
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "xt" => {
                let v = value.to_string();
                if let Some(hash) = v.strip_prefix("urn:btih:") {
                    info_hash = Some(hash.to_string());
                }
            }
            "dn" => display_name = Some(value.into_owned()),
            "tr" => trackers.push(value.into_owned()),
            _ => {}
        }
    }
    let info_hash = info_hash.ok_or_else(|| {
        AetherError::InvalidUrl("magnet URI missing xt=urn:btih:<hash>".to_string())
    })?;
    Ok(MagnetInfo {
        info_hash,
        display_name,
        trackers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_magnet() {
        let info = parse_magnet("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Test%20File&tr=udp%3A%2F%2Ftracker.example.com%3A1337").unwrap();
        assert_eq!(info.info_hash, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(info.display_name.as_deref(), Some("Test File"));
        assert_eq!(info.trackers.len(), 1);
    }
}
