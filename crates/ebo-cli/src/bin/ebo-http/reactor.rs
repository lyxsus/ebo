//! Round-robin byte transport. Every live peer gets one bounded turn per pass.
use super::*;

pub(super) const ACTIVE: usize = 16;
struct Peer {
    socket: TcpStream,
    action: Action,
    deadline: Instant,
    remaining: usize,
    offset: usize,
}

fn write_some(w: &mut impl Write, bytes: &[u8], offset: &mut usize) -> io::Result<bool> {
    let end = (*offset + 1024).min(bytes.len());
    if end == *offset {
        return Ok(true);
    }
    match w.write(&bytes[*offset..end]) {
        Ok(0) => Err(io::ErrorKind::WriteZero.into()),
        Ok(n) => {
            *offset += n;
            Ok(*offset == bytes.len())
        }
        Err(e) if retry(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

fn retry(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
    )
}

impl Peer {
    fn turn(&mut self, program: &Program, pool: Option<&jobs::Pool>) -> io::Result<bool> {
        match &self.action {
            Action::Close => return Ok(false),
            Action::Compute(_, _) => return Err(io::Error::other("unsubmitted action")),
            Action::Pending(pending) => {
                if let Some(action) = pending.poll(program)? {
                    self.action = action;
                    self.deadline = Instant::now() + WRITE_TIME;
                }
            }
            Action::WriteAndClose(data) => {
                if Instant::now() >= self.deadline {
                    return Ok(false);
                }
                if write_some(&mut self.socket, data.as_slice(), &mut self.offset)? {
                    finish(&mut self.socket)?;
                    return Ok(false);
                }
            }
            Action::Read(_) => {
                let mut buf = [0; 4096];
                let (event, n) = if Instant::now() >= self.deadline {
                    ("timeout", 0)
                } else {
                    match self.socket.read(&mut buf) {
                        Ok(0) => ("eof", 0),
                        Ok(n) => ("bytes", n),
                        Err(e) if retry(&e) => return Ok(true),
                        Err(e) => return Err(e),
                    }
                };
                self.remaining = self
                    .remaining
                    .checked_sub(n)
                    .ok_or_else(|| io::Error::other("read budget exhausted"))?;
                let Action::Read(state) = std::mem::replace(&mut self.action, Action::Close) else {
                    unreachable!()
                };
                let next = evaluate(
                    program,
                    "step",
                    vec![
                        state,
                        Value::String(event.into()),
                        Value::Bytes(ebo_binary::Bytes::from(buf[..n].to_vec()).into()),
                    ],
                )?;
                self.action = match next {
                    Action::Compute(input, state) => jobs::start(program, pool, input, state)?,
                    other => other,
                };
                match self.action {
                    Action::Pending(_) => (),
                    Action::WriteAndClose(_) => self.deadline = Instant::now() + WRITE_TIME,
                    Action::Read(_) if event == "bytes" => (),
                    _ => return Ok(false),
                }
            }
        }
        Ok(true)
    }
}

pub(super) fn run(
    program: &Program,
    listener: TcpListener,
    mut left: usize,
    pool: Option<&jobs::Pool>,
) -> io::Result<()> {
    let mut peers = Vec::with_capacity(ACTIVE);
    let mut idle = Instant::now() + IDLE_TIME;
    while left > 0 || !peers.is_empty() {
        while left > 0 && peers.len() < ACTIVE {
            match listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(true)?;
                    peers.push(Peer {
                        socket,
                        action: evaluate(program, "start", vec![])?,
                        deadline: Instant::now() + READ_TIME,
                        remaining: 8192,
                        offset: 0,
                    });
                    left -= 1;
                    idle = Instant::now() + IDLE_TIME;
                }
                Err(e) if retry(&e) || e.kind() == io::ErrorKind::ConnectionAborted => break,
                Err(e) => return Err(e),
            }
        }
        peers.retain_mut(|peer| match peer.turn(program, pool) {
            Ok(keep) => keep,
            Err(e) => {
                eprintln!("connection closed: {e}");
                false
            }
        });
        if peers.is_empty() && left > 0 && Instant::now() >= idle {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

#[test]
fn short_writes_resume_after_backpressure() {
    #[derive(Default)]
    struct Slow(Vec<u8>, bool);
    impl Write for Slow {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                return Err(io::ErrorKind::WouldBlock.into());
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
