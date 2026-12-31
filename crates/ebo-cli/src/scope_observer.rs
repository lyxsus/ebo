//! Each Ebo Live cell is a separate local execution. The shell owns the
//! destination and the cell never gets a file name or a writer.
use crate::observe;
use ebo_runtime::program::execution::{Execution, RunIdentity, stream::Frame};
use std::{path::PathBuf, sync::mpsc, thread, time::Duration};

pub(super) struct Captures {
    directory: PathBuf,
    runtime: [u8; 32],
    turn: usize,
}

impl Captures {
    pub(super) fn new(directory: PathBuf) -> Result<Self, String> {
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory).map_err(|e| e.to_string())?;
        Ok(Self {
            directory,
            runtime: observe::identity([0; 32])?.runtime,
            turn: 0,
        })
    }
    fn open(&self) -> Result<(RunIdentity, observe::Writer), String> {
        // Opaque identities avoid exposing source or input fingerprints.
        let mut id = RunIdentity {
            run: [0; 16],
            program: [0; 32],
            input: [0; 32],
            runtime: self.runtime,
        };
        for bytes in [id.run.as_mut_slice(), &mut id.program, &mut id.input] {
            getrandom::fill(bytes).map_err(|e| e.to_string())?;
        }
        let file = self.directory.join(format!("turn-{}.ndjson", self.turn));
        Ok((id, observe::Writer::open(&file)?))
    }
    pub(super) fn capture<T>(&mut self, run: impl FnOnce(Option<&Execution>) -> T) -> T {
        self.turn += 1;
        let Ok((identity, writer)) = self.open() else {
            eprintln!("warning: unable to observe turn {}", self.turn);
            return run(None);
        };
        let journal = Execution::with_lowered_calls(Some(identity));
        let reader = journal.clone();
        let (done, check) = mpsc::channel::<()>();
        let worker = thread::Builder::new()
            .name("ebo-live-events".into())
            .spawn(move || {
                let mut cursor = 0;
                loop {
                    // Syntax or linking failures can occur before the journal starts.
                    let finished = check
                        .try_recv()
                        .is_err_and(|err| err == mpsc::TryRecvError::Disconnected);
                    let batch = reader.read(
                        cursor,
                        if finished {
                            Duration::ZERO
                        } else {
                            Duration::from_millis(5)
                        },
                    );
                    for event in batch.events {
                        cursor = event.sequence;
                        writer.output.emit(Frame::local(identity, &event, None));
                    }
                    if finished || batch.closed {
                        break;
                    }
                }
                writer.finish();
            });
        let result = run(worker.is_ok().then_some(&journal));
        drop(done);
        if !matches!(worker.map(|w| w.join()), Ok(Ok(()))) {
            eprintln!("warning: incomplete observation for turn {}", self.turn);
        }
        result
    }
}
