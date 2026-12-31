//! The current table, a bounded batch, and one record of lookahead for done.
use super::{err, field, items, list, postgres, record, size, text, word};
use crate::app::Result;
use ebo_runtime::program::Value;
use std::{
    fs::{self, File},
    io::{Read, Take},
};

const LIMIT: usize = 8 << 20;
const CELLS: usize = 131_072;
type Row = (Value, usize);

struct Csv {
    reader: csv::Reader<Take<File>>,
    row: csv::StringRecord,
}

impl Csv {
    fn next(&mut self) -> Result<Option<Row>> {
        // A giant unterminated quoted record must not consume the whole file.
        self.reader.get_mut().set_limit(LIMIT as u64 + 1);
        let start = self.reader.position().byte();
        let present = self.reader.read_record(&mut self.row).map_err(err)?;
        let bytes = self.reader.position().byte() - start;
        if bytes > LIMIT as u64 || self.reader.get_ref().limit() == 0 {
            return Err("CSV record exceeds 8 MiB".into());
        }
        if !present {
            return Ok(None);
        }
        if self.row.len() > 65536 {
            return Err("too many CSV columns".into());
        }
        Ok(Some((list(self.row.iter().map(text)), bytes as usize)))
    }
}

enum Source {
    Csv(Csv),
    Postgres(postgres::Cursor),
}

pub struct Stream {
    source: Source,
    columns: Value,
    pending: Option<Row>,
    limit: usize,
}

impl Stream {
    pub fn open(value: &Value) -> Result<Self> {
        let request = field(value, "request")?;
        let target = word(field(value, "target")?)?;
        let limit = size(field(request, "batchSize")?)?;
        if !(1..=65536).contains(&limit) {
            return Err("batchSize must be 1 to 65536".into());
        }
        let mut pending = None;
        let (source, columns) = match word(field(request, "kind")?)? {
            "Csv" => {
                if !fs::symlink_metadata(target).map_err(err)?.is_file() {
                    return Err("expected regular file".into());
                }
                let file = File::open(target).map_err(err)?;
                let mut csv = Csv {
                    reader: csv::ReaderBuilder::new()
                        .has_headers(false)
                        .from_reader(file.take(LIMIT as u64 + 1)),
                    row: csv::StringRecord::new(),
                };
                let header = match field(request, "header") {
                    Ok(Value::Bool(flag)) => *flag,
                    Err(_) => true,
                    _ => return Err("expected Boolean CSV header".into()),
                };
                let columns = match csv.next()? {
                    None => list(std::iter::empty()),
                    Some((row, _)) if header => row,
                    Some(first) => {
                        let width = items(&first.0)?.len();
                        pending = Some(first);
                        list((1..=width).map(|i| text(format!("column{i}"))))
                    }
                };
                (Source::Csv(csv), columns)
            }
            "Postgres" => {
                let cursor = postgres::open(target, request)?;
                let columns = cursor.columns.clone();
                (Source::Postgres(cursor), columns)
            }
            _ => return Err("unknown table provider".into()),
        };
        let width = items(&columns)?.len().max(1);
        Ok(Self {
            source,
            columns,
            pending,
            limit: limit.min(CELLS / width),
        })
    }

    pub fn batch(&mut self) -> Result<Value> {
        let mut rows = Vec::new();
        let mut remaining = LIMIT;
        loop {
            let next = match self.pending.take() {
                Some(row) => Some(row),
                None => match &mut self.source {
                    Source::Csv(csv) => csv.next()?,
                    Source::Postgres(cursor) => cursor.next()?,
                },
            };
            let Some((row, bytes)) = next else { break };
            if bytes > LIMIT {
                return Err("table record exceeds 8 MiB".into());
            }
            if rows.len() >= self.limit || bytes > remaining {
                self.pending = Some((row, bytes));
                break;
            }
            remaining -= bytes;
            rows.push(row);
        }
        Ok(record([
            ("columns", self.columns.clone()),
            ("rows", list(rows.into_iter())),
            ("done", Value::Bool(self.pending.is_none())),
        ]))
    }
}
