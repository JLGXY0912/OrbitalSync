use crate::protocol::{receive_message, send_message, Message, PROTOCOL_VERSION};
use std::io;
use std::net::TcpStream;

pub fn handshake_client(stream: &mut TcpStream, local_device_id: &str) -> io::Result<String> {
    send_message(
        stream,
        &Message::Hello {
            protocol_version: PROTOCOL_VERSION,
            device_id: local_device_id.to_string(),
        },
    )?;

    match receive_message(stream)? {
        Message::Hello {
            protocol_version,
            device_id,
        } => {
            if protocol_version != PROTOCOL_VERSION {
                let message = format!("unsupported protocol version: {protocol_version}");
                let _ = send_message(stream, &Message::Error { message: message.clone() });
                return Err(io::Error::new(io::ErrorKind::InvalidData, message));
            }
            Ok(device_id)
        }
        Message::Error { message } => Err(io::Error::new(io::ErrorKind::InvalidData, message)),
    }
}

pub fn handshake_server(stream: &mut TcpStream, local_device_id: &str) -> io::Result<String> {
    let remote_device_id = match receive_message(stream)? {
        Message::Hello {
            protocol_version,
            device_id,
        } => {
            if protocol_version != PROTOCOL_VERSION {
                let message = format!("unsupported protocol version: {protocol_version}");
                let _ = send_message(stream, &Message::Error { message: message.clone() });
                return Err(io::Error::new(io::ErrorKind::InvalidData, message));
            }
            device_id
        }
        Message::Error { message } => return Err(io::Error::new(io::ErrorKind::InvalidData, message)),
    };

    send_message(
        stream,
        &Message::Hello {
            protocol_version: PROTOCOL_VERSION,
            device_id: local_device_id.to_string(),
        },
    )?;

    Ok(remote_device_id)
}

#[cfg(test)]
mod tests {
    use super::{handshake_client, handshake_server};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    #[test]
    fn handshake_exchanges_device_ids() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake_server(&mut stream, "server-device").unwrap()
        });

        let mut client_stream = TcpStream::connect(address).unwrap();
        let remote_from_client = handshake_client(&mut client_stream, "client-device").unwrap();

        assert_eq!(remote_from_client, "server-device");
        assert_eq!(server.join().unwrap(), "client-device");
    }

    #[test]
    fn handshake_rejects_unsupported_protocol_version() {
        use crate::protocol::{receive_message, send_message, Message, PROTOCOL_VERSION};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake_server(&mut stream, "server-device")
        });

        let mut client_stream = TcpStream::connect(address).unwrap();
        send_message(
            &mut client_stream,
            &Message::Hello {
                protocol_version: PROTOCOL_VERSION + 1,
                device_id: "client-device".to_string(),
            },
        )
        .unwrap();

        let reply = receive_message(&mut client_stream).unwrap();
        assert_eq!(
            reply,
            Message::Error {
                message: format!("unsupported protocol version: {}", PROTOCOL_VERSION + 1)
            }
        );
        assert!(server.join().unwrap().is_err());
    }
}