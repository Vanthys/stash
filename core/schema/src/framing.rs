pub fn encode_frames(frames: &[Vec<u8>]) -> Vec<u8> {
    let mut buf = Vec::new();
    for frame in frames {
        buf.extend_from_slice(&(frame.len() as u32).to_be_bytes());
        buf.extend_from_slice(frame);
    }
    buf
}

pub fn decode_frames(mut bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    while !bytes.is_empty() {
        if bytes.len() < 4 {
            return None;
        }
        let (len_bytes, rest) = bytes.split_at(4);
        let len = u32::from_be_bytes(len_bytes.try_into().unwrap()) as usize;
        if rest.len() < len {
            return None;
        }
        let (frame, rest) = rest.split_at(len);
        frames.push(frame.to_vec());
        bytes = rest;
    }
    Some(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_empty_and_multiple_frames() {
        let frames: Vec<Vec<u8>> = vec![];
        assert_eq!(decode_frames(&encode_frames(&frames)).unwrap(), frames);

        let frames = vec![b"hello".to_vec(), Vec::new(), b"world!!".to_vec()];
        assert_eq!(decode_frames(&encode_frames(&frames)).unwrap(), frames);
    }

    #[test]
    fn truncated_input_is_rejected() {
        let frames = vec![b"hello".to_vec()];
        let mut encoded = encode_frames(&frames);
        encoded.truncate(encoded.len() - 1);
        assert!(decode_frames(&encoded).is_none());
    }
}
