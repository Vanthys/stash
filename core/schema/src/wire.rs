use serde::{Serialize, de::DeserializeOwned};

#[derive(Debug)]
pub struct EncodeError(postcard::Error);

#[derive(Debug)]
pub struct DecodeError(postcard::Error);

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "failed to encode for the wire: {}", self.0)
    }
}
impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "failed to decode from the wire: {}", self.0)
    }
}
impl std::error::Error for EncodeError {}
impl std::error::Error for DecodeError {}

pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, EncodeError> {
    postcard::to_allocvec(value).map_err(EncodeError)
}

pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, DecodeError> {
    postcard::from_bytes(bytes).map_err(DecodeError)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ItemOp, StashItem};

    #[test]
    fn roundtrips_a_schema_type() {
        let item = StashItem {
            item_id: [1u8; 16],
            created_at: 100,
            modified_at: 100,
            text: "hello".to_string(),
            attachments: Vec::new(),
            group_id: None,
            expires_at: None,
        };
        let op = ItemOp::Add(item);
        let bytes = encode(&op).unwrap();
        assert_eq!(decode::<ItemOp>(&bytes).unwrap(), op);
    }

    #[test]
    fn truncated_bytes_fail_to_decode() {
        let bytes = encode(&ItemOp::Remove {
            item_id: [1u8; 16],
            tombstone_at: 100,
        })
        .unwrap();
        assert!(decode::<ItemOp>(&bytes[..bytes.len() - 1]).is_err());
    }
}
