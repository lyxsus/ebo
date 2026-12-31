//! Observation has its own bounded writer. No worker or scheduler waits on
//! a reader, and the result channel is never used for telemetry.
use ebo_runtime::program::execution::{
    Phase, RunIdentity,
    stream::{Frame, MAX_BYTES, MAX_RECORDS},
};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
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

const QUEUE: usize = 512;
const WORKERS: usize = QUEUE - 64;
const SAMPLES: usize = QUEUE / 2;

#[derive(Default)]
struct Pressure {
    incomplete: AtomicBool,
    workers: AtomicUsize,
}

#[derive(Clone)]
pub struct Output {
    tx: mpsc::SyncSender<Box<Frame>>,
    pressure: Arc<Pressure>,
}

pub struct Writer {
    pub output: Output,
    done: mpsc::Receiver<io::Result<()>>,
}

impl Output {
    fn channel() -> (Self, mpsc::Receiver<Box<Frame>>) {
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        (
            Self {
                tx,
                pressure: Arc::default(),
            },
            rx,
        )
    }

    /// A burst of worker progress must leave room for worker transitions
    /// and coordinator receipts. Keep one FIFO so reserved slots cannot
    /// reorder a producer's stream. No scheduler waits for space.
    pub fn emit(&self, frame: Frame) -> bool {
        let worker = frame.producer.worker_id.is_some();
        let limit = if frame.phase == Phase::Running {
            SAMPLES
        } else {
            WORKERS
        };
        if (!worker || self.pressure.workers.fetch_add(1, Ordering::Relaxed) < limit)
            && self.tx.try_send(Box::new(frame)).is_ok()
        {
            return true;
        }
        if worker {
            self.pressure.workers.fetch_sub(1, Ordering::Relaxed);
        }
        self.pressure.incomplete.store(true, Ordering::Relaxed);
        false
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
        let file = options
            .open(path)
            .map_err(|e| format!("observation file: {e}"))?;
        let (output, rx) = Output::channel();
        let pressure = output.pressure.clone();
        let (finish, done) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("ebo-observer".into())
            .spawn(move || {
                let write = || -> io::Result<()> {
                    let mut file = io::BufWriter::with_capacity(64 << 10, file);
                    let mut total = 0;
                    let mut records = 0;
                    while let Ok(first) = rx.recv() {
                        // Flush a burst of ready frames together, never wait
                        // for another frame while a live one is buffered.
                        for frame in std::iter::once(first).chain(rx.try_iter().take(31)) {
                            if frame.producer.worker_id.is_some() {
                                pressure.workers.fetch_sub(1, Ordering::Relaxed);
                            }
                            let bytes = frame.line().map_err(io::Error::other)?;
                            total += bytes.len();
                            records += 1;
                            if records > MAX_RECORDS || total > MAX_BYTES {
                                return Err(io::Error::other("observation limit reached"));
                            }
                            file.write_all(&bytes)?;
                        }
                        file.flush()?;
                    }
                    file.get_ref().sync_data()
                };
                let _ = finish.send(write());
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { output, done })
    }

    /// Call after dropping all producers. Failures affect the coverage report
    /// only. Readers can independently detect missing sequences or terminals.
    pub fn finish(self) {
        let pressure = self.output.pressure.clone();
        drop(self.output);
        if !matches!(self.done.recv_timeout(Duration::from_secs(2)), Ok(Ok(())))
            || pressure.incomplete.load(Ordering::Relaxed)
        {
            eprintln!("warning: incomplete observation stream");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ebo_runtime::program::execution::{
        Kind,
        stream::{Key, Producer},
    };

    #[test]
    fn stalled_writer_preserves_space_for_receipts_and_fifo_order() {
        let (output, rx) = Output::channel();
        let id = RunIdentity {
            run: [1; 16],
            program: [2; 32],
            input: [3; 32],
            runtime: [4; 32],
        };
        let worker = Producer::worker(2, 1);
        let key = Key::task(7, 1);
        let mut sample = Frame::new(
            id,
            worker,
            1,
            key.child(worker, 0),
            Kind::NativeMap,
            Phase::Running,
            0,
        );
        sample.parent = Some(key);
        for seq in 1..=SAMPLES {
            sample.sequence = seq;
            assert!(output.emit(sample.clone()));
        }
        assert!(!output.emit(sample.clone()));
        sample.phase = Phase::Completed;
        for seq in SAMPLES + 1..=WORKERS {
            sample.sequence = seq;
            assert!(output.emit(sample.clone()));
        }
        assert!(!output.emit(sample));
        for seq in WORKERS + 1..=QUEUE {
            let accepted = Frame::new(
                id,
                Producer::COORDINATOR,
                seq,
                key,
                Kind::Remote,
                Phase::Accepted,
                0,
            );
            assert!(output.emit(accepted));
        }
        assert!(output.pressure.incomplete.load(Ordering::Relaxed));
        assert_eq!(output.pressure.workers.load(Ordering::Relaxed), WORKERS);
        drop(output);
        assert!(rx.into_iter().map(|frame| frame.sequence).eq(1..=QUEUE));
    }
}
