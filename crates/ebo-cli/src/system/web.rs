//! An HTTP server whose requests come as events. Each one has a thread for its
//! socket, because reading a body, sending a reply and discarding an unread
//! body can all wait for the client.
use super::{err, field, items, list, record, size, text, word};
use crate::app::Result;
use ebo_runtime::program::Value;
use std::{
    collections::HashMap,
    io::Read,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread::{Builder, sleep, spawn},
    time::Duration,
};
use tiny_http::{Header, Request, Response, Server};

enum Event {
    Request {
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        orders: Sender<Order>,
    },
    /// The bytes of a body, unless there are too many or reading failed.
    Body { bytes: Option<Vec<u8>>, whole: bool },
}

enum Order {
    Read(usize),
    Reply(Response<std::io::Cursor<Vec<u8>>>),
}

pub struct Web {
    pub address: String,
    events: Receiver<(i64, Event)>,
    open: HashMap<i64, Sender<Order>>,
}

/// Carry out what the program decides about one request.
fn attend(id: i64, mut request: Request, events: &Sender<(i64, Event)>) -> Option<()> {
    let (orders, inbox) = channel();
    let headers = request.headers().iter().map(|h| {
        let name = h.field.as_str().as_str().to_ascii_lowercase();
        (name, h.value.as_str().to_owned())
    });
    let event = Event::Request {
        method: request.method().to_string(),
        url: request.url().to_owned(),
        headers: headers.collect(),
        orders,
    };
    events.send((id, event)).ok()?;
    loop {
        match inbox.recv().ok()? {
            Order::Read(limit) => {
                let mut bytes = vec![];
                let body = request.as_reader().take(limit as u64 + 1);
                let read = { body }.read_to_end(&mut bytes);
                let whole = bytes.len() <= limit;
                let bytes = (read.is_ok() && whole).then_some(bytes);
                events.send((id, Event::Body { bytes, whole })).ok()?;
            }
            Order::Reply(response) => {
                if let Err(error) = request.respond(response) {
                    eprintln!("response failed: {error}");
                }
                return Some(());
            }
        }
    }
}

impl Web {
    /// Serve at most this many requests at the same time.
    pub fn open(port: u16, most: usize) -> Result<Self> {
        let server = Server::http(("127.0.0.1", port)).map_err(err)?;
        let address = server.server_addr().to_string();
        let (sender, events) = channel();
        let sender = Arc::new(sender);
        // The threads are detached, so a panic of the program ends the process.
        spawn(move || {
            for (id, request) in (0..).zip(server.incoming_requests()) {
                while Arc::strong_count(&sender) > most {
                    sleep(Duration::from_millis(10));
                }
                let sender = sender.clone();
                let work = move || {
                    attend(id, request, &sender);
                };
                if let Err(error) = Builder::new().spawn(work) {
                    eprintln!("request dropped: {error}");
                }
            }
        });
        Ok(Self {
            address,
            events,
            open: HashMap::new(),
        })
    }

    pub fn next(&mut self) -> Result<Value> {
        let (id, event) = self.events.recv().map_err(err)?;
        let id = ("id", Value::Integer(id));
        Ok(match event {
            Event::Request {
                method,
                url,
                headers,
                orders,
            } => {
                if let Value::Integer(id) = id.1 {
                    self.open.insert(id, orders);
                }
                let headers = headers
                    .into_iter()
                    .map(|(name, value)| record([("name", text(name)), ("value", text(value))]));
                record([
                    ("kind", text("request")),
                    id,
                    ("method", text(method)),
                    ("url", text(url)),
                    ("headers", list(headers)),
                ])
            }
            Event::Body { bytes, whole } => {
                let body = bytes.and_then(|bytes| String::from_utf8(bytes).ok());
                record([
                    ("kind", text("body")),
                    id,
                    ("text", body.map_or(Value::Null, text)),
                    ("whole", Value::Bool(whole)),
                ])
            }
        })
    }

    /// Ask for the body of a request. It comes as an event.
    pub fn read(&self, value: &Value) -> Result<()> {
        let id = size(field(value, "id")?)? as i64;
        let orders = self.open.get(&id).ok_or("no such request")?;
        let limit = size(field(value, "limit")?)?;
        orders.send(Order::Read(limit)).map_err(err)
    }

    pub fn reply(&mut self, value: &Value) -> Result<()> {
        let id = size(field(value, "id")?)? as i64;
        let orders = self.open.remove(&id).ok_or("no such request")?;
        let body = word(field(value, "body")?)?;
        let status = size(field(value, "status")?)? as u16;
        let mut response = Response::from_string(body).with_status_code(status);
        for header in items(field(value, "headers")?)? {
            let name = word(field(header, "name")?)?;
            let header = Header::from_bytes(name, word(field(header, "value")?)?);
            response.add_header(header.map_err(|()| "invalid header")?);
        }
        // The client may be gone already.
        let _ = orders.send(Order::Reply(response));
        Ok(())
    }
}
