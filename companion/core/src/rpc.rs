//! A small, thread based client for the wezterm mux protocol.
//!
//! Requests are matched with their responses by serial number.
//! Unsolicited PDUs (serial 0) are pushed by the server when panes change;
//! those are forwarded to the engine via a channel.

use anyhow::{anyhow, bail, Context};
use codec::{DecodedPdu, Pdu};
use std::collections::HashMap;
use std::io::{BufReader, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Events produced by the reader thread
#[derive(Debug)]
pub enum Inbound {
    /// A PDU that was not a response to one of our requests
    Unilateral(Box<Pdu>),
    /// The stream was closed or became corrupt
    Closed(String),
}

pub struct MuxRpc {
    writer: Mutex<Box<dyn Write + Send>>,
    pending: Mutex<Pending>,
    next_serial: AtomicU64,
}

#[derive(Default)]
struct Pending {
    waiters: HashMap<u64, SyncSender<Pdu>>,
    /// Set once the reader has stopped; no new requests are accepted
    closed: Option<String>,
}

impl MuxRpc {
    /// Spawns the reader thread and returns the client.
    /// Inbound events are delivered to `events`, wrapped by `wrap`.
    pub fn spawn<E, F>(
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        events: Sender<E>,
        wrap: F,
    ) -> Arc<Self>
    where
        E: Send + 'static,
        F: Fn(Inbound) -> E + Send + 'static,
    {
        let rpc = Arc::new(Self {
            writer: Mutex::new(writer),
            pending: Mutex::new(Pending::default()),
            next_serial: AtomicU64::new(1),
        });

        let weak = Arc::downgrade(&rpc);
        std::thread::Builder::new()
            .name("mux-reader".to_string())
            .spawn(move || {
                let mut reader = BufReader::new(reader);
                let reason = loop {
                    match Pdu::decode(&mut reader) {
                        Ok(DecodedPdu { serial, pdu }) => {
                            let Some(rpc) = weak.upgrade() else {
                                break "client dropped".to_string();
                            };
                            let waiter = if serial == 0 {
                                None
                            } else {
                                rpc.pending.lock().unwrap().waiters.remove(&serial)
                            };
                            match waiter {
                                Some(tx) => {
                                    tx.send(pdu).ok();
                                }
                                None => {
                                    if events
                                        .send(wrap(Inbound::Unilateral(Box::new(pdu))))
                                        .is_err()
                                    {
                                        break "engine stopped".to_string();
                                    }
                                }
                            }
                        }
                        Err(err) => break format!("{err:#}"),
                    }
                };
                log::debug!("mux reader finished: {reason}");
                if let Some(rpc) = weak.upgrade() {
                    let mut pending = rpc.pending.lock().unwrap();
                    pending.closed.replace(reason.clone());
                    // Dropping the senders wakes up any waiting callers
                    pending.waiters.clear();
                }
                events.send(wrap(Inbound::Closed(reason))).ok();
            })
            .expect("failed to spawn mux reader thread");

        rpc
    }

    /// Sends a request and waits for its response.
    /// An `ErrorResponse` from the server is turned into an error.
    pub fn call(&self, pdu: Pdu, timeout: Duration) -> anyhow::Result<Pdu> {
        let name = pdu.pdu_name();
        let serial = self.next_serial.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = sync_channel(1);
        {
            let mut pending = self.pending.lock().unwrap();
            if let Some(reason) = &pending.closed {
                bail!("connection closed: {reason}");
            }
            pending.waiters.insert(serial, tx);
        }

        let write_result = (|| -> anyhow::Result<()> {
            let mut writer = self.writer.lock().unwrap();
            pdu.encode(&mut *writer, serial)?;
            writer.flush()?;
            Ok(())
        })();
        if let Err(err) = write_result {
            self.pending.lock().unwrap().waiters.remove(&serial);
            return Err(err).with_context(|| format!("sending {name}"));
        }

        let response = match rx.recv_timeout(timeout) {
            Ok(pdu) => pdu,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                self.pending.lock().unwrap().waiters.remove(&serial);
                bail!("timed out waiting for response to {name}");
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                let reason = self
                    .pending
                    .lock()
                    .unwrap()
                    .closed
                    .clone()
                    .unwrap_or_else(|| "unknown reason".to_string());
                bail!("connection closed while waiting for response to {name}: {reason}");
            }
        };

        match response {
            Pdu::ErrorResponse(err) => Err(anyhow!("{name} failed: {}", err.reason)),
            pdu => Ok(pdu),
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use codec::{GetCodecVersionResponse, Ping, Pong, UnitResponse};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::mpsc::channel;

    /// A fake server that answers Ping with Pong, and pushes a unilateral
    /// PDU before answering anything else.
    fn fake_server(mut stream: UnixStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        while let Ok(decoded) = Pdu::decode(&mut reader) {
            let response = match decoded.pdu {
                Pdu::Ping(_) => Pdu::Pong(Pong {}),
                Pdu::GetCodecVersion(_) => {
                    Pdu::UnitResponse(UnitResponse {})
                        .encode(&mut stream, 0)
                        .unwrap();
                    Pdu::GetCodecVersionResponse(GetCodecVersionResponse {
                        codec_vers: codec::CODEC_VERSION,
                        version_string: "test".to_string(),
                        executable_path: PathBuf::from("/bin/wezterm"),
                        config_file_path: None,
                    })
                }
                _ => Pdu::ErrorResponse(codec::ErrorResponse {
                    reason: "nope".to_string(),
                }),
            };
            response.encode(&mut stream, decoded.serial).unwrap();
        }
    }

    #[test]
    fn request_response_and_unilateral() {
        let (client, server) = UnixStream::pair().unwrap();
        std::thread::spawn(move || fake_server(server));
        let (tx, rx) = channel();
        let rpc = MuxRpc::spawn(
            Box::new(client.try_clone().unwrap()),
            Box::new(client.try_clone().unwrap()),
            tx,
            |e| e,
        );
        let timeout = Duration::from_secs(5);

        assert!(matches!(
            rpc.call(Pdu::Ping(Ping {}), timeout).unwrap(),
            Pdu::Pong(_)
        ));
        match rpc
            .call(Pdu::GetCodecVersion(codec::GetCodecVersion {}), timeout)
            .unwrap()
        {
            Pdu::GetCodecVersionResponse(r) => assert_eq!(r.version_string, "test"),
            other => panic!("unexpected {other:?}"),
        }
        match rx.recv_timeout(timeout).unwrap() {
            Inbound::Unilateral(pdu) if matches!(*pdu, Pdu::UnitResponse(_)) => {}
            other => panic!("unexpected {other:?}"),
        }

        let err = rpc
            .call(Pdu::ListPanes(codec::ListPanes {}), timeout)
            .unwrap_err();
        assert_eq!(err.to_string(), "ListPanes failed: nope");

        client.shutdown(std::net::Shutdown::Both).unwrap();
        match rx.recv_timeout(timeout).unwrap() {
            Inbound::Closed(_) => {}
            other => panic!("unexpected {other:?}"),
        }
        let err = rpc.call(Pdu::Ping(Ping {}), timeout).unwrap_err();
        assert!(err.to_string().starts_with("connection closed"), "{err}");
    }
}
