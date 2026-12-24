//! Copies of this program that run beside it and talk in lines.
use super::{Result, err, items, record, size, text, word};
use ebo_runtime::program::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
    time::Duration,
};

struct Peer {
    child: Child,
    input: Option<ChildStdin>,
    reader: Option<JoinHandle<()>>,
    lines: Receiver<Result<Vec<u8>>>,
}

/// Ends every process that still runs.
#[derive(Default)]
pub struct Peers(Vec<Option<Peer>>);

impl Peer {
    /// Its environment is empty. A line with more bytes than the limit is cut
    /// after it, and is the last one.
    fn start(arguments: &[Value], limit: usize) -> Result<Self> {
        let arguments = arguments.iter().map(word).collect::<Result<Vec<_>>>()?;
        let mut child = Command::new(std::env::current_exe().map_err(err)?)
            .args(arguments)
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
        let input = child.stdin.take();
        let output = child.stdout.take().ok_or("a process has no output")?;
        let (send, lines) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut output = BufReader::new(output);
            loop {
                let mut line = vec![];
                let most = limit as u64 + 1;
                let read = output.by_ref().take(most).read_until(b'\n', &mut line);
                if matches!(read, Ok(0)) {
                    break;
                }
                let last = read.is_err() || line.len() > limit;
                if send.send(read.map(|_| line).map_err(err)).is_err() || last {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            input,
            reader: Some(reader),
            lines,
        })
    }

    /// Send a line. The answer is its number of bytes.
    fn tell(&mut self, line: &str) -> Result<Value> {
        let input = self.input.as_mut().ok_or("the process has no input")?;
        let line = format!("{line}\n");
        input.write_all(line.as_bytes()).map_err(err)?;
        input.flush().map_err(err)?;
        Ok(Value::Integer(line.len() as i64))
    }

    /// The next line, whose text is null if it is not UTF-8.
    fn hear(&self, most: Duration) -> Result<Value> {
        let line = self.lines.recv_timeout(most).map_err(err)??;
        let size = Value::Integer(line.len() as i64);
        let line = String::from_utf8(line).map_or(Value::Null, text);
        Ok(record([("text", line), ("size", size)]))
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        drop(self.input.take());
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Peers {
    /// The number of a new process.
    pub fn start(&mut self, arguments: &Value, limit: &Value) -> Result<Value> {
        let peer = Peer::start(items(arguments)?, size(limit)?)?;
        self.0.push(Some(peer));
        Ok(Value::Integer(self.0.len() as i64 - 1))
    }

    fn at(&mut self, peer: &Value) -> Result<&mut Option<Peer>> {
        let peer = self.0.get_mut(size(peer)?);
        peer.ok_or_else(|| "no such process".into())
    }

    pub fn tell(&mut self, peer: &Value, line: &Value) -> Result<Value> {
        let peer = self.at(peer)?.as_mut().ok_or("the process ended")?;
        peer.tell(word(line)?)
    }

    pub fn hear(&mut self, peer: &Value, milliseconds: &Value) -> Result<Value> {
        let peer = self.at(peer)?.as_ref().ok_or("the process ended")?;
        peer.hear(Duration::from_millis(size(milliseconds)? as u64))
    }

    pub fn end(&mut self, peer: &Value) -> Result<()> {
        *self.at(peer)? = None;
        Ok(())
    }
}
