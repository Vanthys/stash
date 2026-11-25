use crate::PROTOCOL_VERSION;

const PREFIX_LEN: usize = 4;

/// Versions are small numbers. A larger prefix is arbitrary bytes, not another version.
const MAX_VERSION: u32 = u16::MAX as u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionError {
    /// Not even a version prefix. Not from a device of ours.
    Missing,
    Mismatch {
        ours: u32,
        theirs: u32,
    },
}

impl std::fmt::Display for VersionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VersionError::Missing => write!(f, "not a stash message"),
            VersionError::Mismatch { ours, theirs } => write!(
                f,
                "the other device speaks protocol version {theirs}, this one {ours}: update the older app"
            ),
        }
    }
}

impl std::error::Error for VersionError {}

pub fn frame(payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(PREFIX_LEN + payload.len());
    bytes.extend_from_slice(&PROTOCOL_VERSION.to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// What came in, before the message itself is checked.
pub enum Received<T> {
    Message(T),
    /// From a device on another protocol version.
    Incompatible(VersionError),
    /// Not a message of ours.
    Malformed,
}

/// `wire::encode`, framed with the protocol version.
pub fn encode<T: serde::Serialize>(value: &T) -> Vec<u8> {
    frame(&crate::wire::encode(value).expect("a freshly built message always encodes"))
}

pub fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Received<T> {
    match unframe(bytes) {
        Ok(payload) => crate::wire::decode(payload).map_or(Received::Malformed, Received::Message),
        Err(e @ VersionError::Mismatch { .. }) => Received::Incompatible(e),
        Err(VersionError::Missing) => Received::Malformed,
    }
}

/// The payload, if the sender's version is ours.
pub fn unframe(bytes: &[u8]) -> Result<&[u8], VersionError> {
    let (prefix, payload) = bytes.split_at_checked(PREFIX_LEN).ok_or(VersionError::Missing)?;
    let theirs = u32::from_be_bytes(prefix.try_into().expect("the prefix is four bytes"));
    if theirs > MAX_VERSION {
        Err(VersionError::Missing)
    } else if theirs == PROTOCOL_VERSION {
        Ok(payload)
    } else {
        Err(VersionError::Mismatch {
            ours: PROTOCOL_VERSION,
            theirs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_a_payload() {
        assert_eq!(unframe(&frame(b"hello")).unwrap(), b"hello");
        assert_eq!(unframe(&frame(b"")).unwrap(), b"");
    }

    #[test]
    fn another_version_is_reported_with_both_numbers() {
        let mut bytes = frame(b"hello");
        bytes[..4].copy_from_slice(&(PROTOCOL_VERSION + 1).to_be_bytes());
        assert_eq!(
            unframe(&bytes),
            Err(VersionError::Mismatch {
                ours: PROTOCOL_VERSION,
                theirs: PROTOCOL_VERSION + 1
            })
        );
    }

    #[test]
    fn arbitrary_bytes_are_not_taken_for_another_version() {
        assert_eq!(unframe(b"not a wire envelope"), Err(VersionError::Missing));
    }

    #[test]
    fn too_short_to_hold_a_version_is_missing() {
        assert_eq!(unframe(&[0, 0, 2]), Err(VersionError::Missing));
    }

    #[test]
    fn prefix_is_pinned() {
        // Changing this breaks reading the version of every older device.
        assert_eq!(frame(b"x"), [0, 0, 0, PROTOCOL_VERSION as u8, b'x']);
    }
}
