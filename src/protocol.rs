use crate::frame::{read_frame, write_frame};
use crate::Manifest;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const PROTOCOL_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    Hello {
        protocol_version: u32,
        device_id: String,
    },
    AuthChallenge {
        nonce: String,
    },
    AuthResponse {
        proof: String,
    },
    Manifest {
        manifest: Manifest,
    },
    NeedObjects {
        hashes: Vec<String>,
    },
    /// Object header. Its raw bytes follow this JSON frame on the same stream.
    Object {
        sha256: String,
        size: u64,
    },
    ObjectsDone,
    Error {
        message: String,
    },
}

pub fn send_message<W: Write>(writer: &mut W, message: &Message) -> io::Result<()> {
    let payload = serde_json::to_vec(message).map_err(io::Error::other)?;
    write_frame(writer, &payload)
}

pub fn receive_message<R: Read>(reader: &mut R) -> io::Result<Message> {
    let payload = read_frame(reader)?;
    serde_json::from_slice(&payload).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::{receive_message, send_message, Message, PROTOCOL_VERSION};
    use crate::frame::write_frame;
    use std::io::Cursor;

    #[test]
    fn hello_message_round_trip() {
        let message = Message::Hello {
            protocol_version: PROTOCOL_VERSION,
            device_id: "laptop".to_string(),
        };

        let mut encoded = Vec::new();
        send_message(&mut encoded, &message).unwrap();

        let mut reader = Cursor::new(encoded);
        let decoded = receive_message(&mut reader).unwrap();

        assert_eq!(decoded, message);
    }

    #[test]
    fn invalid_json_is_rejected() {
        let mut encoded = Vec::new();
        write_frame(&mut encoded, b"not json").unwrap();

        let mut reader = Cursor::new(encoded);
        assert!(receive_message(&mut reader).is_err());
    }

    #[test]
    fn object_transfer_messages_round_trip() {
        let messages = [
            Message::NeedObjects {
                hashes: vec!["a".repeat(64)],
            },
            Message::Object {
                sha256: "b".repeat(64),
                size: 42,
            },
            Message::ObjectsDone,
        ];

        let mut encoded = Vec::new();
        for message in &messages {
            send_message(&mut encoded, message).unwrap();
        }

        let mut reader = Cursor::new(encoded);
        for message in messages {
            assert_eq!(receive_message(&mut reader).unwrap(), message);
        }
    }

    #[test]
    fn auth_messages_round_trip() {
        let messages = [
            Message::AuthChallenge {
                nonce: "nonce-1".to_string(),
            },
            Message::AuthResponse {
                proof: "proof-1".to_string(),
            },
        ];

        let mut encoded = Vec::new();
        for message in &messages {
            send_message(&mut encoded, message).unwrap();
        }

        let mut reader = Cursor::new(encoded);
        for message in messages {
            assert_eq!(receive_message(&mut reader).unwrap(), message);
        }
    }
}