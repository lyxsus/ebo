//! Cancellation is a durable coordinator decision followed by a separate
//! request and confirmation at each worker. Silence proves no termination.
use super::*;
use config::Client;
use ledger::{Pending, Revocation};
use std::time::{Duration, Instant};
use transport::Connection;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Stopped,
    Unconfirmed,
}

pub fn confirm(channel: &Connection, pending: Pending, mut phase: impl FnMut(Phase)) -> Stop {
    phase(Phase::CancelRequested);
    let mut acknowledged = false;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let request = Request::Cancel {
            id: pending.id,
            boot: pending.boot,
        };
        let response = channel.request(&request);
        match response {
            Ok(Response::Cancellation { id, stopped }) if id == pending.id => {
                if !acknowledged {
                    acknowledged = true;
                    phase(Phase::Acknowledged);
                }
                if stopped {
                    phase(Phase::Stopped);
                    return Stop::Stopped;
                }
            }
            _ => break,
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    phase(Phase::Unconfirmed);
    Stop::Unconfirmed
}

pub fn request(config: &Client, directory: &Path, consumer: &str) -> Result<Json> {
    config.check()?;
    let pending = match ledger::revoke(directory, config, consumer)? {
        Revocation::Retained => return Ok(serde_json::json!({"status":"retained"})),
        Revocation::Complete => return Ok(serde_json::json!({"status":"completed"})),
        Revocation::Stop(pending) => pending,
    };
    let tls = config.tls.client()?;
    let mut unconfirmed = 0;
    for route in &pending {
        let Ok(channel) = Connection::new(tls.clone(), &config.workers[route.index]) else {
            unconfirmed += 1;
            continue;
        };
        if confirm(&channel, *route, |_| {}) == Stop::Unconfirmed {
            unconfirmed += 1
        }
    }
    Ok(serde_json::json!({
        "status":if unconfirmed==0{"stopped"}else{"unconfirmed"},
        "attempts":pending.len(),"unconfirmed":unconfirmed,
    }))
}
