use clap::Parser;
use codec::{Pdu, SetClientId};
use config::ConfigHandle;
use mux::activity::Activity;
use mux::client::ClientId;
use mux::Mux;
use std::io::{Read, Write};
use std::sync::Arc;
use wezterm_client::client::{unix_connect_with_retry, Client};
use wezterm_client::domain::ClientDomainConfig;

#[derive(Debug, Parser, Clone)]
pub struct ProxyCommand {}

impl ProxyCommand {
    pub async fn run(&self, client: Client, _config: &ConfigHandle) -> anyhow::Result<()> {
        // The client object we created above will have spawned
        // the server if needed, so now all we need to do is turn
        // ourselves into basically netcat.

        // Extract the selected configuration from the client,
        // closing it in the process
        let ClientDomainConfig::Unix(unix_dom) = client.into_client_domain_config() else {
            anyhow::bail!("expected client to have connected to a unix domain");
        };

        let mux = Arc::new(mux::Mux::new(None));
        Mux::set_mux(&mux);

        let target = unix_dom.target();
        let mut stream = unix_connect_with_retry(&target, false, None)?;
        register_as_proxy(&mut stream)?;

        // Spawn a thread to pull data from the socket and write
        // it to stdout
        let duped = stream.try_clone()?;
        let activity = Activity::new();
        std::thread::spawn(move || {
            let stdout = std::io::stdout();
            consume_stream_then_exit_process(duped, stdout.lock(), activity);
        });

        // and pull data from stdin and write it to the socket
        let activity = Activity::new();
        std::thread::spawn(move || {
            let stdin = std::io::stdin();
            consume_stream_then_exit_process(stdin.lock(), stream, activity);
        });

        // Wait forever; the stdio threads will terminate on EOF
        smol::future::pending().await
    }
}

/// Tells the server that this connection is a proxy, and consumes the reply.
fn register_as_proxy<S: Read + Write>(stream: &mut S) -> anyhow::Result<()> {
    let pdu = Pdu::SetClientId(SetClientId {
        client_id: ClientId::new(),
        is_proxy: true,
    });
    let serial = 1;
    pdu.encode(&mut *stream, serial)?;
    // The server can send unilateral PDUs (serial 0), such as notifications,
    // before the reply. Skip them until the reply: if the reply stayed in the
    // stream, it would go to the real client, whose first request also has
    // serial 1, and that request would fail with "unexpected response".
    while Pdu::decode(&mut *stream)?.serial != serial {}
    Ok(())
}

fn consume_stream<F: Read, T: Write>(mut from_stream: F, mut to_stream: T) -> anyhow::Result<()> {
    let mut buf = [0u8; 8192];

    loop {
        let size = from_stream.read(&mut buf)?;
        if size == 0 {
            break;
        }
        to_stream.write_all(&buf[0..size])?;
        to_stream.flush()?;
    }
    Ok(())
}

fn consume_stream_then_exit_process<F: Read, T: Write>(
    from_stream: F,
    to_stream: T,
    activity: Activity,
) -> ! {
    consume_stream(from_stream, to_stream).ok();
    std::thread::sleep(std::time::Duration::new(2, 0));
    drop(activity);
    std::process::exit(0);
}

#[cfg(test)]
mod test {
    use super::*;
    use codec::{Pong, TabTitleChanged, UnitResponse};
    use std::io::Cursor;

    /// An in-memory server connection: reads come from `from_server`,
    /// writes go to `to_server`.
    struct FakeServer {
        from_server: Cursor<Vec<u8>>,
        to_server: Vec<u8>,
    }

    impl Read for FakeServer {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.from_server.read(buf)
        }
    }

    impl Write for FakeServer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.to_server.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn register_skips_unilateral_pdus_before_the_reply() {
        let mut from_server = vec![];
        // A notification that the server pushed before it answered SetClientId.
        Pdu::TabTitleChanged(TabTitleChanged {
            tab_id: 1,
            title: "main".to_string(),
        })
        .encode(&mut from_server, 0)
        .unwrap();
        // The reply to the proxy's SetClientId.
        Pdu::UnitResponse(UnitResponse {})
            .encode(&mut from_server, 1)
            .unwrap();
        // The reply to the real client's first request, which also has serial 1.
        Pdu::Pong(Pong {}).encode(&mut from_server, 1).unwrap();

        let mut server = FakeServer {
            from_server: Cursor::new(from_server),
            to_server: vec![],
        };
        register_as_proxy(&mut server).unwrap();

        let sent = Pdu::decode(Cursor::new(server.to_server)).unwrap();
        assert_eq!(sent.serial, 1);
        assert!(matches!(
            sent.pdu,
            Pdu::SetClientId(SetClientId { is_proxy: true, .. })
        ));

        // The proxy must have consumed its own reply, so that the real client
        // receives the answer to its own request first.
        let next = Pdu::decode(&mut server.from_server).unwrap();
        assert_eq!(next.serial, 1);
        assert!(
            matches!(next.pdu, Pdu::Pong(_)),
            "the client would receive {:?}",
            next.pdu
        );
    }
}
