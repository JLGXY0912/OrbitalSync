use std::io::{self, Read, Write};

pub const MAX_FRAME_SIZE: usize = 1024 * 1024;

pub fn write_frame<W: Write>(writer: &mut W, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_FRAME_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("frame too large: {} bytes", payload.len()),
        ));
    }

    let length = (payload.len() as u32).to_be_bytes();
    writer.write_all(&length)?;
    writer.write_all(payload)?;
    writer.flush()
}

pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<Vec<u8>> {
    let mut length_bytes = [0u8; 4];
    reader.read_exact(&mut length_bytes)?;
    let length = u32::from_be_bytes(length_bytes) as usize;

    if length > MAX_FRAME_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame too large: {length} bytes"),
        ));
    }

    let mut payload = vec![0u8; length];
    reader.read_exact(&mut payload)?;
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::{read_frame, write_frame, MAX_FRAME_SIZE};
    use std::io::{Cursor, ErrorKind};

    #[test]
    fn frames_round_trip() {
        let mut encoded = Vec::new();
        write_frame(&mut encoded, b"hello").unwrap();
        write_frame(&mut encoded, b"").unwrap();

        let mut reader = Cursor::new(encoded);
        assert_eq!(read_frame(&mut reader).unwrap(), b"hello".to_vec());
        assert_eq!(read_frame(&mut reader).unwrap(), Vec::<u8>::new());
        assert!(read_frame(&mut reader).is_err());
    }

    #[test]
    fn read_rejects_oversized_frame() {
        let length = (MAX_FRAME_SIZE as u32 + 1).to_be_bytes();
        let mut reader = Cursor::new(length.to_vec());

        let error = read_frame(&mut reader).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn read_rejects_truncated_payload() {
        let mut data = 5u32.to_be_bytes().to_vec();
        data.extend_from_slice(b"abc");

        let mut reader = Cursor::new(data);
        let error = read_frame(&mut reader).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
    }
}