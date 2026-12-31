//! Observation has its own bounded writer. No worker or scheduler waits on
//! a reader, and the result channel is never used for telemetry.
use ebo_runtime::program::execution::{
    RunIdentity,
    stream::{Frame, MAX_BYTES, MAX_RECORDS},
};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

pub fn identity(program: [u8; 32]) -> Result<RunIdentity, String> {
    let mut run = [0; 16];
    let mut input = [0; 32];
    getrandom::fill(&mut run).map_err(|e| e.to_string())?;
    getrandom::fill(&mut input).map_err(|e| e.to_string())?;
    let mut binary = File::open(std::env::current_exe().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    io::copy(&mut binary, &mut hash).map_err(|e| e.to_string())?;
    Ok(RunIdentity {
        run,
        input,
        program,
        runtime: hash.finalize().into(),
    })
}

#[derive(Clone)]
pub struct Output {
    tx: mpsc::SyncSender<Box<Frame>>,
    incomplete: Arc<AtomicBool>,
}

pub struct Writer {
    pub output: Output,
    done: mpsc::Receiver<io::Result<()>>,
}

impl Output {
    pub fn emit(&self, frame: Frame) {
        if self.tx.try_send(Box::new(frame)).is_err() {
            self.incomplete.store(true, Ordering::Relaxed);
        }
    }
}

impl Writer {
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(path)
            .map_err(|e| format!("observation file: {e}"))?;
        let (tx, rx) = mpsc::sync_channel::<Box<Frame>>(512);
        let (finish, done) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("ebo-observer".into())
            .spawn(move || {
                let write = || -> io::Result<()> {
                    let mut total = 0;
                    for (index, frame) in rx.into_iter().enumerate() {
                        let bytes = frame.line().map_err(io::Error::other)?;
                        total += bytes.len();
                        if index >= MAX_RECORDS || total > MAX_BYTES {
                            return Err(io::Error::other("observation limit reached"));
                        }
                        file.write_all(&bytes)?;
                    }
                    file.sync_data()
                };
                let _ = finish.send(write());
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            output: Output {
                tx,
                incomplete: Arc::new(AtomicBool::new(false)),
            },
            done,
        })
    }

    /// Call after dropping all producers. Failures affect the coverage report
    /// only. Readers can independently detect missing sequences or terminals.
    pub fn finish(self) {
        let incomplete = self.output.incomplete.clone();
        drop(self.output);
        if !matches!(self.done.recv_timeout(Duration::from_secs(2)), Ok(Ok(())))
            || incomplete.load(Ordering::Relaxed)
        {
            eprintln!("warning: incomplete observation stream");
        }
    }
}
