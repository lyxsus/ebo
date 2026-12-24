//! A file of tables with one transaction at a time. Rows have a number as the
//! key and a text, texts have a text as the key, marks have a number for a
//! text, and a set has only its keys.
use super::{err, field, items, list, record, size, text, word};
use crate::app::Result;
use ebo_runtime::program::Value;
use redb::{
    Database, ReadTransaction, ReadableDatabase, ReadableTable, TableDefinition, WriteTransaction,
};
use std::collections::BTreeSet;

type Rows<'a> = TableDefinition<'a, u64, &'static str>;
type Texts<'a> = TableDefinition<'a, &'static str, &'static str>;
type Marks<'a> = TableDefinition<'a, &'static str, u64>;
type Keys<'a> = TableDefinition<'a, &'static str, ()>;

enum Change {
    Read(ReadTransaction),
    Write(Box<WriteTransaction>),
}

/// The transaction ends before the file closes.
pub struct Tables {
    change: Change,
    _file: Database,
}

/// Read a table in either kind of transaction.
macro_rules! read {
    ($tables:expr, $kind:ident, $name:expr, |$table:ident| $body:expr) => {
        match &$tables.change {
            Change::Read(change) => {
                let $table = change.open_table($kind::new($name)).map_err(err)?;
                $body
            }
            Change::Write(change) => {
                let $table = change.open_table($kind::new($name)).map_err(err)?;
                $body
            }
        }
    };
}

fn number(value: u64) -> Result<Value> {
    Ok(Value::Integer(i64::try_from(value).map_err(err)?))
}

impl Tables {
    pub fn open(path: &str, create: bool, write: bool) -> Result<Self> {
        let file = match create {
            true => Database::create(path),
            false => Database::open(path),
        };
        let file = file.map_err(err)?;
        let change = match write {
            true => Change::Write(Box::new(file.begin_write().map_err(err)?)),
            false => Change::Read(file.begin_read().map_err(err)?),
        };
        Ok(Self {
            change,
            _file: file,
        })
    }

    pub fn commit(self) -> Result<()> {
        match self.change {
            Change::Read(_) => Ok(()),
            Change::Write(change) => change.commit().map_err(err),
        }
    }

    fn writing(&self) -> Result<&WriteTransaction> {
        match &self.change {
            Change::Read(_) => Err("the tables are open for reading".into()),
            Change::Write(change) => Ok(change),
        }
    }

    pub fn perform(&self, primitive: &str, value: &Value) -> Result<Value> {
        let name = word(field(value, "table")?)?;
        let key = || field(value, "key");
        let keys = || {
            let keys = items(field(value, "keys")?)?.iter();
            keys.map(word).collect::<Result<BTreeSet<_>>>()
        };
        let mut changed = 0;
        match primitive {
            "lastRow" => {
                return read!(self, Rows, name, |t| {
                    let last = t.last().map_err(err)?;
                    last.map_or(Ok(Value::Null), |(key, _)| number(key.value()))
                });
            }
            "rowAt" => {
                let key = size(key()?)? as u64;
                return read!(self, Rows, name, |t| {
                    let found = t.get(key).map_err(err)?;
                    Ok(found.map_or(Value::Null, |v| text(v.value())))
                });
            }
            "addRow" => {
                let mut table = self.writing()?.open_table(Rows::new(name)).map_err(err)?;
                let row = word(field(value, "text")?)?;
                table.insert(size(key()?)? as u64, row).map_err(err)?;
            }
            "textAt" => {
                let key = word(key()?)?;
                return read!(self, Texts, name, |t| {
                    let found = t.get(key).map_err(err)?;
                    Ok(found.map_or(Value::Null, |v| text(v.value())))
                });
            }
            "setText" => {
                let mut table = self.writing()?.open_table(Texts::new(name)).map_err(err)?;
                let row = word(field(value, "text")?)?;
                table.insert(word(key()?)?, row).map_err(err)?;
            }
            "markOf" => {
                let key = word(key()?)?;
                return read!(self, Marks, name, |t| {
                    let found = t.get(key).map_err(err)?;
                    found.map_or(Ok(Value::Null), |v| number(v.value()))
                });
            }
            "setMarks" => {
                let mut table = self.writing()?.open_table(Marks::new(name)).map_err(err)?;
                let mark = size(field(value, "mark")?)? as u64;
                for key in keys()? {
                    table.insert(key, mark).map_err(err)?;
                }
            }
            "keysWith" => {
                let prefix = word(field(value, "prefix")?)?;
                return read!(self, Keys, name, |t| {
                    let mut found = vec![];
                    for row in t.range(prefix..).map_err(err)? {
                        let (key, _) = row.map_err(err)?;
                        if !key.value().starts_with(prefix) {
                            break;
                        }
                        found.push(text(key.value()));
                    }
                    Ok(list(found.into_iter()))
                });
            }
            // How many keys were new.
            "addKeys" => {
                let mut table = self.writing()?.open_table(Keys::new(name)).map_err(err)?;
                for key in keys()? {
                    changed += i64::from(table.insert(key, ()).map_err(err)?.is_none());
                }
            }
            // How many keys were there.
            "dropKeys" => {
                let mut table = self.writing()?.open_table(Keys::new(name)).map_err(err)?;
                for key in keys()? {
                    changed += i64::from(table.remove(key).map_err(err)?.is_some());
                }
            }
            // Leave exactly these keys.
            "replaceKeys" => {
                let mut table = self.writing()?.open_table(Keys::new(name)).map_err(err)?;
                let (mut added, mut removed) = (keys()?, vec![]);
                for row in table.iter().map_err(err)? {
                    let (key, _) = row.map_err(err)?;
                    if !added.remove(key.value()) {
                        removed.push(key.value().to_owned());
                    }
                }
                for key in &removed {
                    table.remove(key.as_str()).map_err(err)?;
                }
                for key in &added {
                    table.insert(key, ()).map_err(err)?;
                }
                return Ok(record([
                    ("added", list(added.into_iter().map(text))),
                    ("removed", list(removed.into_iter().map(text))),
                ]));
            }
            _ => return Err(format!("unknown primitive {primitive}")),
        }
        Ok(Value::Integer(changed))
    }
}
