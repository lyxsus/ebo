//! Check backpressure with real pipes. Keep a duplicate of each child endpoint
//! so the parent can inspect both queues without consuming the pending edit.
#[cfg(unix)]
mod posix {
    use serde_json::{Value, json};
    use std::{
        io::{self, BufRead, BufReader, PipeReader, PipeWriter, Read, Write},
        os::fd::AsRawFd,
        path::Path,
        process::{Child, Command, Stdio},
        thread::sleep,
        time::{Duration, Instant},
    };

    const FIRST: &str = "<urn:a> <urn:tasks:tag> 1 .";
    const SECOND: &str = "<urn:b> <urn:tasks:tag> 2 .";
    const LIMIT: usize = 274433;
    fn unread(pipe: &PipeReader) -> usize {
        let mut n: libc::c_int = 0;
        // SAFETY: the descriptor remains open and FIONREAD writes a single int.
        assert_eq!(
            unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut n) },
            0
        );
        n.try_into().unwrap()
    }
    fn frame(v: Value) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(&v).unwrap();
        bytes.push(b'\n');
        bytes
    }
    fn accepted(n: usize) -> Value {
        json!({"status":"accepted","revision":n,"output":n%2})
    }
    struct Owner {
        child: Child,
        incoming: PipeReader,
        tx: Option<PipeWriter>,
        rx: Option<BufReader<PipeReader>>,
        outgoing: Option<PipeWriter>,
    }
    impl Drop for Owner {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
    impl Owner {
        fn open(bin: &Path, name: &str, entry: &str) -> Self {
            let (incoming, tx) = io::pipe().unwrap();
            let (rx, outgoing) = io::pipe().unwrap();
            let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../integration/live")
                .join(name);
            let child = Command::new(bin)
                .arg("live")
                .arg(fixture)
                .arg(entry)
                .stdin(incoming.try_clone().unwrap())
                .stdout(outgoing.try_clone().unwrap())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut owner = Self {
                child,
                incoming,
                tx: Some(tx),
                rx: Some(BufReader::new(rx)),
                outgoing: Some(outgoing),
            };
            owner.expect(json!({"status":"ready","revision":0}));
            owner
        }
        fn send(&mut self, v: Value) {
            self.tx.as_mut().unwrap().write_all(&frame(v)).unwrap();
        }
        fn expect(&mut self, v: Value) -> usize {
            let mut line = vec![];
            self.rx
                .as_mut()
                .unwrap()
                .take((LIMIT + 256) as u64)
                .read_until(b'\n', &mut line)
                .unwrap();
            assert_eq!(line.last(), Some(&b'\n'));
            assert!(
                serde_json::from_slice::<Value>(&line).unwrap() == v,
                "unexpected reply"
            );
            line.len()
        }
        fn pause(&mut self, request: Value, advance: &mut impl FnMut()) -> usize {
            let mut poll = libc::pollfd {
                fd: self.outgoing.as_ref().unwrap().as_raw_fd(),
                events: libc::POLLOUT,
                revents: 0,
            };
            loop {
                // SAFETY: one live pollfd, with no retained references.
                let n = unsafe { libc::poll(&mut poll, 1, 0) };
                assert!(n >= 0 && self.child.try_wait().unwrap().is_none());
                if n == 0 {
                    break;
                }
                sleep(Duration::from_millis(2));
            }
            let held = unread(self.rx.as_ref().unwrap().get_ref());
            assert!((1..LIMIT).contains(&held));
            let bytes = frame(request);
            self.tx.as_mut().unwrap().write_all(&bytes).unwrap();
            advance();
            assert!(self.child.try_wait().unwrap().is_none());
            assert_eq!(held, unread(self.rx.as_ref().unwrap().get_ref()));
            assert_eq!(bytes.len(), unread(&self.incoming));
            held
        }
        fn finish(mut self, broken: bool) -> i32 {
            self.outgoing.take();
            let start = Instant::now();
            let status = loop {
                if let Some(code) = self.child.try_wait().unwrap() {
                    break code.code().unwrap();
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                sleep(Duration::from_millis(2));
            };
            let mut err = String::new();
            self.child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut err)
                .unwrap();
            if broken {
                assert_eq!(status, 2);
                assert!(err.contains(&format!("os error {}", libc::EPIPE)));
            } else {
                assert_eq!(status, 0, "{err}");
                assert!(err.is_empty());
                if let Some(mut reader) = self.rx.take() {
                    assert!(reader.fill_buf().unwrap().is_empty());
                }
            }
            status
        }
    }
    fn descriptors() -> std::collections::BTreeSet<std::ffi::OsString> {
        std::fs::read_dir("/dev/fd")
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect()
    }
    pub fn run() {
        let binary = std::env::args_os().nth(1).expect("supply Ebo CLI");
        let bin = Path::new(&binary);
        // A wedged CLI must also bound a blocking read from a child.
        // SAFETY: this standalone executable owns its process alarm.
        unsafe {
            libc::alarm(30);
        }
        let before = descriptors();
        let mut peer = Owner::open(bin, "count.ebo", "counter");
        peer.send(json!({"base":0,"add":FIRST}));
        peer.send(json!({"base":1,"remove":FIRST}));
        let size = frame(accepted(1)).len() + frame(accepted(2)).len();
        let pipe = peer.rx.as_ref().unwrap().get_ref();
        while unread(pipe) < size {
            sleep(Duration::from_millis(2));
        }
        assert_eq!(unread(pipe), size);
        peer.expect(accepted(1));
        peer.expect(accepted(2));
        let mut revision = 2;
        let mut advance = || {
            for _ in 0..4 {
                let op = if revision % 2 == 0 { "add" } else { "remove" };
                peer.send(json!({"base":revision,(op):FIRST}));
                revision += 1;
                peer.expect(accepted(revision));
            }
        };
        let mut slow = Owner::open(bin, "pressure.ebo", "pressure");
        slow.send(json!({"base":0,"add":format!("{FIRST} {SECOND}")}));
        slow.expect(json!({"status":"error","revision":0,"error":"live output exceeds maxBytes"}));
        slow.send(json!({"base":0,"add":FIRST}));
        let mut held = vec![slow.pause(json!({"base":1,"add":SECOND}), &mut advance)];
        let large =
            |n, c: &str| json!({"status":"accepted","revision":n,"output":vec![c.repeat(64);4096]});
        let mut lengths = vec![slow.expect(large(1, "a"))];
        held.push(slow.pause(json!({"cancel":true}), &mut advance));
        lengths.push(slow.expect(large(2, "b")));
        slow.expect(json!({"status":"cancelled","revision":2}));
        let cancelled = slow.finish(false);
        let mut lost = Owner::open(bin, "pressure.ebo", "pressure");
        lost.send(json!({"base":2}));
        lost.expect(
            json!({"status":"error","revision":0,"error":"stale feed revision","resnapshot":true}),
        );
        lost.send(json!({"base":0,"add":FIRST}));
        held.push(lost.pause(json!({"cancel":true}), &mut advance));
        lost.rx.take();
        let disconnected = lost.finish(true);
        let mut idle = Owner::open(bin, "count.ebo", "counter");
        idle.rx.take();
        advance();
        assert!(idle.child.try_wait().unwrap().is_none());
        idle.tx.take();
        let idle_eof = idle.finish(false);
        peer.tx.take();
        let eof = peer.finish(false);
        assert_eq!(before, descriptors());
        println!(
            "{}",
            json!({
            "unreadSmallReplies":2,"unreadBytes":size,"heldBytes":held,"replyBytes":lengths,
            "peerRevision":revision,"peerEditsWhileBlocked":revision-2-4,
            "exitCodes":{"cancel":cancelled,"disconnect":disconnected,"idleEOF":idle_eof,"eof":eof},
            "descriptorsRestored":true
            })
        );
    }
}
fn main() {
    #[cfg(unix)]
    posix::run();
    #[cfg(not(unix))]
    panic!("POSIX pipes required");
}
