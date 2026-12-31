//! Local PostgreSQL queries for an explicit app io grant.
use super::{field, items, list, record, text, word};
use crate::app::Result;
use ebo_runtime::program::Value;
use postgres::{
    Client, Config, NoTls, SimpleQueryMessage,
    types::{ToSql, Type},
};
use std::{env, time::Duration};

fn problem(error: postgres::Error) -> String {
    match error.as_db_error() {
        Some(db) => format!("Postgres {}: {}", db.code().code(), db.message()),
        None => format!("Postgres: {error}"),
    }
}

pub struct Cursor {
    client: Client,
    pub columns: Value,
    pending: std::vec::IntoIter<SimpleQueryMessage>,
    exhausted: bool,
}

pub fn open(database: &str, value: &Value) -> Result<Cursor> {
    let sql = word(field(value, "text")?)?;
    let params = match field(value, "params") {
        Ok(v) => items(v)?,
        Err(_) => &[],
    };
    if sql.len() > 1_048_576 || params.len() > 1024 {
        return Err("Postgres query limit".into());
    }
    let values = params
        .iter()
        .map(|v| match v {
            Value::Null => Ok(None),
            _ => word(v).map(Some),
        })
        .collect::<Result<Vec<_>>>()?;
    let bindings = values
        .iter()
        .map(|v| v as &(dyn ToSql + Sync))
        .collect::<Vec<_>>();
    let mut config = Config::new();
    let user = env::var("PGUSER")
        .or_else(|_| env::var("USER"))
        .map_err(|_| "set PGUSER")?;
    config
        .host("127.0.0.1")
        .user(&user)
        .dbname(database)
        .connect_timeout(Duration::from_secs(5))
        .options("-c statement_timeout=15000 -c idle_in_transaction_session_timeout=15000");
    if let Ok(port) = env::var("PGPORT") {
        config.port(port.parse().map_err(|_| "invalid PGPORT")?);
    }
    if let Ok(password) = env::var("PGPASSWORD") {
        config.password(password);
    }
    let mut client = config.connect(NoTls).map_err(problem)?;
    // One connection owns the transaction across callbacks. Closing it also
    // rolls back on early termination, including a failure in the Ebo program.
    client.batch_execute("BEGIN READ ONLY").map_err(problem)?;
    // Extended protocol enforces one statement and keeps parameter data out of SQL.
    // FETCH uses text format for all PostgreSQL types, including custom enums.
    let statement = client
        .prepare_typed(
            &format!("DECLARE ebo_rows NO SCROLL CURSOR FOR {sql}"),
            &vec![Type::TEXT; bindings.len()],
        )
        .map_err(problem)?;
    if statement.params().len() != bindings.len() {
        return Err("Postgres parameter count mismatch".into());
    }
    client.execute(&statement, &bindings).map_err(problem)?;
    let mut cursor = Cursor {
        client,
        columns: Value::Null,
        pending: Vec::new().into_iter(),
        exhausted: false,
    };
    cursor.fetch()?;
    Ok(cursor)
}

impl Cursor {
    fn fetch(&mut self) -> Result<()> {
        let mut messages = self
            .client
            .simple_query("FETCH 128 FROM ebo_rows")
            .map_err(problem)?
            .into_iter();
        let Some(SimpleQueryMessage::RowDescription(fields)) = messages.next() else {
            return Err("missing Postgres columns".into());
        };
        if matches!(self.columns, Value::Null) {
            self.columns = list(fields.iter().map(|c| text(c.name())));
        }
        self.pending = messages;
        Ok(())
    }

    pub fn next(&mut self) -> Result<Option<(Value, usize)>> {
        while !self.exhausted {
            match self.pending.next() {
                Some(SimpleQueryMessage::Row(row)) => {
                    let mut bytes = 0;
                    let cells = list((0..row.len()).map(|i| {
                        let cell = row.get(i);
                        bytes += 1 + cell.map_or(0, str::len);
                        cell.map_or(Value::Null, text)
                    }));
                    return Ok(Some((cells, bytes)));
                }
                Some(SimpleQueryMessage::CommandComplete(n)) if n < 128 => {
                    self.client.batch_execute("ROLLBACK").map_err(problem)?;
                    self.exhausted = true;
                }
                None => self.fetch()?,
                _ => {}
            }
        }
        Ok(None)
    }
}

pub fn query(value: &Value) -> Result<Value> {
    let mut cursor = open(word(field(value, "database")?)?, value)?;
    let mut rows = Vec::new();
    let mut budget = 8 * 1024 * 1024usize;
    while let Some((row, bytes)) = cursor.next()? {
        if rows.len() >= 10_000 {
            return Err("Postgres row limit".into());
        }
        budget = budget.checked_sub(bytes).ok_or("Postgres result limit")?;
        rows.push(row);
    }
    Ok(record([
        ("columns", cursor.columns),
        ("rows", list(rows.into_iter())),
    ]))
}
