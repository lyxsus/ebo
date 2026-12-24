//! Threads that run functions of a command written in Ebo.
use super::{System, err, list, text, word};
use crate::app::{Result, link};
use ebo_runtime::{lang::Tool, program::Value};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread::{Builder, JoinHandle},
};

/// Do each job in a copy of the tool on one of several threads. The answers
/// have the order of the jobs.
pub fn spread(file: &str, workers: usize, jobs: Vec<String>) -> Result<Value> {
    let next = AtomicUsize::new(0);
    let work = || -> Result<Vec<(usize, String)>> {
        let mut system = System {
            programs: HashMap::from([(String::new(), link(file)?.into())]),
            ..System::default()
        };
        let tool = Tool::named("actors");
        let mut done = vec![];
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(job) = jobs.get(at) else {
                return Ok(done);
            };
            let answer = tool.run("work", vec![text(job.as_str())], &mut system)?;
            done.push((at, word(&answer)?.to_owned()));
        }
    };
    let mut done = std::thread::scope(|scope| -> Result<Vec<_>> {
        let workers: Vec<_> = (0..workers)
            .map(|_| {
                let thread = Builder::new().stack_size(32 << 20);
                thread.spawn_scoped(scope, work).map_err(err)
            })
            .collect::<Result<_>>()?;
        let mut done = vec![];
        for worker in workers {
            done.extend(worker.join().map_err(|_| "worker failed")??);
        }
        Ok(done)
    })?;
    done.sort();
    Ok(list(done.into_iter().map(|(_, answer)| text(answer))))
}

struct Worker {
    jobs: SyncSender<String>,
    answers: Receiver<Result<String>>,
    thread: JoinHandle<()>,
}

/// Workers that stay for many jobs. The first job that fails cancels the rest.
pub struct Team {
    workers: Vec<Worker>,
    cancelled: Arc<AtomicBool>,
}

impl Team {
    /// Each worker calls `prepare` of the tool once, then `work` for each job
    /// with what `prepare` gave.
    pub fn new(tool: &str, workers: usize, shared: &str) -> Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut team = Self {
            workers: vec![],
            cancelled: cancelled.clone(),
        };
        for _ in 0..workers {
            let (jobs, inbox) = sync_channel::<String>(1);
            let (outbox, answers) = sync_channel(1);
            let (tool, shared) = (tool.to_owned(), shared.to_owned());
            let cancelled = cancelled.clone();
            let work = move || {
                let tool = Tool::named(&tool);
                let mut system = System {
                    cancelled: cancelled.clone(),
                    ..System::default()
                };
                let ready = tool.run("prepare", vec![text(shared)], &mut system);
                while let Ok(job) = inbox.recv() {
                    let answer = ready.clone().and_then(|ready| {
                        system.lines.clear();
                        let answer = tool.run("work", vec![ready, text(job)], &mut system)?;
                        Ok(word(&answer)?.to_owned())
                    });
                    if answer.is_err() {
                        cancelled.store(true, Ordering::Release);
                    }
                    if outbox.send(answer).is_err() {
                        break;
                    }
                }
            };
            let thread = Builder::new().stack_size(32 << 20).spawn(work);
            team.workers.push(Worker {
                jobs,
                answers,
                thread: thread.map_err(err)?,
            });
        }
        Ok(team)
    }

    pub fn hand(&self, worker: usize, job: &str) -> Result<()> {
        let worker = self.workers.get(worker).ok_or("no such worker")?;
        let sent = worker.jobs.send(job.to_owned());
        sent.map_err(|_| "worker unavailable".into())
    }

    /// The answer of a worker to its oldest job.
    pub fn take(&self, worker: usize) -> Result<Value> {
        let worker = self.workers.get(worker).ok_or("no such worker")?;
        Ok(text(worker.answers.recv().map_err(|_| "worker stopped")??))
    }
}

impl Drop for Team {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        for Worker {
            jobs,
            answers,
            thread,
        } in self.workers.drain(..)
        {
            drop((jobs, answers));
            let _ = thread.join();
        }
    }
}
