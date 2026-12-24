//! Connections that take turns on one thread. Each one reads, writes or waits
//! for a worker, and what comes of it is an event.
use super::{Result, err, jobs, record, size};
use ebo_binary::Bytes;
use ebo_runtime::program::Value;
use std::{
    collections::BTreeMap,
    io::{self, ErrorKind, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

enum Work {
    Nothing,
    Read,
    Write(Bytes, usize),
    Wait(Receiver<jobs::Receipt>),
}

struct Peer {
    socket: TcpStream,
    work: Work,
    deadline: Instant,
}

/// What a turn of a peer gave.
enum Turn {
    Blocked,
    Moved,
    Event(&'static str, Value),
}

pub struct Sockets {
    listener: TcpListener,
    peers: BTreeMap<usize, Peer>,
    /// The number of the next peer, and of the one that had the last event.
    next: usize,
    last: usize,
    /// When the last client came.
    came: Instant,
}

fn retry(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock)
}

fn write_some(w: &mut impl Write, bytes: &[u8], offset: &mut usize) -> io::Result<bool> {
    let end = (*offset + 1024).min(bytes.len());
    if end == *offset {
        return Ok(true);
    }
    match w.write(&bytes[*offset..end]) {
        Ok(0) => Err(ErrorKind::WriteZero.into()),
        Ok(n) => {
            *offset += n;
            Ok(*offset == bytes.len())
        }
        Err(e) if retry(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Closing with unread input can reset the connection before the peer sees its
/// end. Discard at most 64 KiB already queued, and never wait.
fn finish(stream: &mut TcpStream) -> io::Result<()> {
    stream.shutdown(Shutdown::Write)?;
    let mut discard = [0; 4096];
    for _ in 0..16 {
        match stream.read(&mut discard) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn chunk(bytes: &[u8]) -> Value {
    record([
        ("size", Value::Integer(bytes.len() as i64)),
        ("bytes", Value::Bytes(Bytes::from(bytes.to_vec()).into())),
    ])
}

impl Peer {
    fn turn(&mut self) -> io::Result<Turn> {
        let late = Instant::now() >= self.deadline;
        Ok(match &mut self.work {
            Work::Nothing => Turn::Blocked,
            Work::Read if late => Turn::Event("timeout", chunk(&[])),
            Work::Read => {
                let mut buffer = [0; 4096];
                match self.socket.read(&mut buffer) {
                    Ok(0) => Turn::Event("eof", chunk(&[])),
                    Ok(n) => Turn::Event("bytes", chunk(&buffer[..n])),
                    Err(e) if retry(&e) => Turn::Blocked,
                    Err(e) => return Err(e),
                }
            }
            Work::Write(..) if late => Turn::Event("closed", Value::Null),
            Work::Write(bytes, offset) => {
                let before = *offset;
                if write_some(&mut self.socket, bytes.as_slice(), offset)? {
                    finish(&mut self.socket)?;
                    Turn::Event("closed", Value::Null)
                } else if *offset > before {
                    Turn::Moved
                } else {
                    Turn::Blocked
                }
            }
            Work::Wait(_) if late => Turn::Event("late", Value::Null),
            Work::Wait(answer) => match answer.try_recv() {
                Ok(Ok(receipt)) => match ebo_runtime::program::decode(receipt) {
                    Ok(receipt) => Turn::Event("answer", receipt),
                    Err(e) => return Err(io::Error::other(e)),
                },
                Ok(Err(reason)) => Turn::Event("failed", super::text(reason)),
                Err(TryRecvError::Empty) => Turn::Blocked,
                Err(TryRecvError::Disconnected) => Turn::Event("failed", Value::Null),
            },
        })
    }
}

fn event(kind: &'static str, peer: usize, value: Value) -> Value {
    record([
        ("kind", super::text(kind)),
        ("peer", Value::Integer(peer as i64)),
        ("value", value),
    ])
}

impl Sockets {
    pub fn new(listener: TcpListener) -> Result<Self> {
        listener.set_nonblocking(true).map_err(err)?;
        Ok(Self {
            listener,
            peers: BTreeMap::new(),
            next: 0,
            last: 0,
            came: Instant::now(),
        })
    }

    fn accept(&mut self) -> Result<Option<usize>> {
        let socket = match self.listener.accept() {
            Ok((socket, _)) => socket,
            Err(e) if retry(&e) || e.kind() == ErrorKind::ConnectionAborted => return Ok(None),
            Err(e) => return Err(err(e)),
        };
        socket.set_nonblocking(true).map_err(err)?;
        self.came = Instant::now();
        let peer = Peer {
            socket,
            work: Work::Nothing,
            deadline: self.came,
        };
        self.next += 1;
        self.peers.insert(self.next, peer);
        Ok(Some(self.next))
    }

    /// The next thing that happens. Peers take turns, starting with the one
    /// after the last event. A closed peer is gone.
    pub fn next(&mut self, accept: bool, idle: Duration) -> Result<Value> {
        loop {
            if accept && let Some(peer) = self.accept()? {
                return Ok(event("opened", peer, Value::Null));
            }
            let mut moved = false;
            let after = self.peers.range(self.last + 1..).map(|(id, _)| *id);
            let before = self.peers.range(..=self.last).map(|(id, _)| *id);
            for id in after.chain(before).collect::<Vec<_>>() {
                let peer = self.peers.get_mut(&id).expect("a known peer");
                let turn = peer
                    .turn()
                    .unwrap_or_else(|e| Turn::Event("closed", super::text(e.to_string())));
                match turn {
                    Turn::Blocked => {}
                    Turn::Moved => moved = true,
                    Turn::Event(kind, value) => {
                        peer.work = Work::Nothing;
                        self.last = id;
                        if kind == "closed" {
                            self.peers.remove(&id);
                        }
                        return Ok(event(kind, id, value));
                    }
                }
            }
            if accept && self.peers.is_empty() && self.came.elapsed() >= idle {
                return Ok(event("idle", 0, Value::Null));
            }
            if !moved {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn at(&mut self, peer: &Value) -> Result<&mut Peer> {
        let peer = self.peers.get_mut(&size(peer)?);
        peer.ok_or_else(|| "no such connection".into())
    }

    /// Read some bytes. Without a time the earlier one still counts.
    pub fn receive(&mut self, peer: &Value, most: Option<Duration>) -> Result<()> {
        let peer = self.at(peer)?;
        peer.work = Work::Read;
        if let Some(most) = most {
            peer.deadline = Instant::now() + most;
        }
        Ok(())
    }

    /// Write all bytes and close.
    pub fn send(&mut self, peer: &Value, bytes: Bytes, most: Duration) -> Result<()> {
        let peer = self.at(peer)?;
        peer.work = Work::Write(bytes, 0);
        peer.deadline = Instant::now() + most;
        Ok(())
    }

    /// Wait for the answer of a worker. A late one is discarded with its
    /// channel, so it cannot reach another peer.
    pub fn wait(
        &mut self,
        peer: &Value,
        answer: Receiver<jobs::Receipt>,
        most: Duration,
    ) -> Result<()> {
        let peer = self.at(peer)?;
        peer.work = Work::Wait(answer);
        peer.deadline = Instant::now() + most;
        Ok(())
    }

    pub fn drop(&mut self, peer: &Value) -> Result<()> {
        self.peers.remove(&size(peer)?);
        Ok(())
    }
}

#[test]
fn short_writes_resume_after_backpressure() {
    #[derive(Default)]
    struct Slow(Vec<u8>, bool);
    impl Write for Slow {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                return Err(ErrorKind::WouldBlock.into());
            }
            let n = bytes.len().min(3);
            self.0.extend_from_slice(&bytes[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut sink = Slow::default();
    let mut offset = 0;
    let data = vec![7; 8192];
    for _ in 0..6000 {
        if write_some(&mut sink, &data, &mut offset).unwrap() {
            break;
        }
    }
    assert_eq!(sink.0, data);
}
