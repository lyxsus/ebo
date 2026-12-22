//! A local, bounded JSON-lines transport. Handlers do not resolve sources.
//! Each peer is a fresh copy of this binary with one projected shard.
use super::{Result, err};
use ebo_runtime::distributed::{Command, Fragment, Shard};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Stdio},
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
    time::Duration,
};

const MAX_FRAME: u64 = 4096;

fn read<T: DeserializeOwned>(reader: &mut impl BufRead) -> Result<Option<(T, usize)>> {
    let mut buf = vec![];
    let n = reader
        .take(MAX_FRAME + 1)
        .read_until(b'\n', &mut buf)
        .map_err(err)?;
    if n == 0 {
        return Ok(None);
    }
    if n as u64 > MAX_FRAME || buf.last() != Some(&b'\n') {
        return Err("truncated or oversized worker frame".into());
    }
    Ok(Some((serde_json::from_slice(&buf).map_err(err)?, n)))
}

fn write<T: Serialize>(output: &mut impl Write, msg: &T) -> Result<usize> {
    let mut bytes = serde_json::to_vec(msg).map_err(err)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_FRAME {
        return Err("oversized worker frame".into());
    }
    output.write_all(&bytes).map_err(err)?;
    output.flush().map_err(err)?;
    Ok(bytes.len())
}

pub(super) fn serve() -> Result<bool> {
    let input = io::stdin();
    let mut input = input.lock();
    let mut output = io::stdout().lock();
    let (shard, _) = read::<Shard>(&mut input)?.ok_or("missing shard")?;
    shard.validate()?;
    for _ in 0..16 {
        let Some((request, _)) = read::<Command>(&mut input)? else {
            return Ok(true);
        };
        write(&mut output, &shard.respond(&request)?)?;
    }
    Err("worker frame budget reached".into())
}

pub(super) struct Worker {
    child: Child,
    input: Option<ChildStdin>,
    reader: Option<JoinHandle<()>>,
    channel: Receiver<Result<(Fragment, usize)>>,
}

impl Worker {
    pub fn start(shard: &Shard) -> Result<(Self, usize)> {
        let mut child = std::process::Command::new(std::env::current_exe().map_err(err)?)
            .args(["app", "cluster", "worker"])
            .env_clear()
            .env(
                ebo_runtime::memory::VARIABLE,
                ebo_runtime::memory::inherited(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?;
        let mut output = BufReader::new(child.stdout.take().ok_or("worker pipe unavailable")?);
        let (send, recv) = mpsc::channel();
        let reader = thread::spawn(move || {
            loop {
                match read::<Fragment>(&mut output) {
                    Ok(Some(frame)) => {
                        if send.send(Ok(frame)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        let _ = send.send(Err(e));
                        break;
                    }
                }
            }
        });
        let mut peer = Self {
            input: child.stdin.take(),
            child,
            reader: Some(reader),
            channel: recv,
        };
        let n = write(peer.input.as_mut().ok_or("missing worker stdin")?, shard)?;
        Ok((peer, n))
    }

    pub fn send(&mut self, request: &Command) -> Result<usize> {
        write(self.input.as_mut().ok_or("worker already closed")?, request)
    }
    pub fn receive(&self) -> Result<(Fragment, usize)> {
        self.channel
            .recv_timeout(Duration::from_secs(5))
            .map_err(|e| format!("worker unavailable: {e}"))?
    }
    pub fn crash(&mut self) -> Result<()> {
        self.child.kill().map_err(err)?;
        self.child.wait().map_err(err)?;
        Ok(())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.input.take());
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        if let Some(thread) = self.reader.take() {
            let _ = thread.join();
        }
    }
}
