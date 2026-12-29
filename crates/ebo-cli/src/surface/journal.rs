//! Opt-in journal for a local, disposable synthetic surface. One Ebonest
//! transaction advances the head and records an immutable snapshot. Another
//! surface may win the same base, so check OUR receipt, not just the number.
//! The only externally invocable writer is the program's external reducer.
//! Only shared data is eligible. Upload-enabled programs must project a
//! restart-safe allowlist with durable(data). Idempotence is checked here,
//! confidentiality of the allowlist is the program author's obligation.
//!
//! EBO_SURFACE_DB: absolute path, absent on first run, dedicated to this app.
//! EBO_SURFACE_LIB: absolute path to the trusted Ebonest C library.
//! EBO_SURFACE_REDACT=1: require durable(data), including on cold recovery.
//! EBO_SURFACE_KEY: optional 64 hex digits enabling bearer-only POST /source
//! with {"base":N,"event":{"kind":"source",...}} and no Origin header.
use super::*;
use sha2::{Digest, Sha256};
use std::ffi::{CString, c_char, c_void};

type Open = unsafe extern "C" fn(*const c_char, i32, *mut *mut c_char) -> *mut c_void;
type Run = unsafe extern "C" fn(*const c_void, *const c_char) -> *mut c_char;
type Free = unsafe extern "C" fn(*mut c_char);
type Close = unsafe extern "C" fn(*mut c_void);

struct Database {
    handle: *mut c_void,
    query: Run,
    update: Run,
    free: Free,
    close: Close,
}

impl Database {
    #[cfg(unix)]
    fn open(path: &str) -> Result<Self> {
        let lib =
            std::env::var("EBO_SURFACE_LIB").map_err(|_| "set EBO_SURFACE_LIB to libebo_db")?;
        if !Path::new(&lib).is_absolute() {
            return Err("expected absolute Ebonest library path".into());
        }
        let lib = CString::new(lib).map_err(err)?;
        let path = CString::new(path).map_err(err)?;
        // SAFETY: operator-selected Ebonest library, ABI from include/ebo_db.h.
        // Keep the library loaded for process lifetime, including TLS cleanup.
        unsafe {
            let library = libc::dlopen(lib.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if library.is_null() {
                return Err("cannot load Ebonest library".into());
            }
            let symbol = |name: &std::ffi::CStr| {
                let p = libc::dlsym(library, name.as_ptr());
                if p.is_null() {
                    Err("incompatible Ebonest library")
                } else {
                    Ok(p)
                }
            };
            let open = std::mem::transmute::<*mut c_void, Open>(symbol(c"ebo_db_open_v1")?);
            let query = std::mem::transmute::<*mut c_void, Run>(symbol(c"ebo_db_query_v1")?);
            let update = std::mem::transmute::<*mut c_void, Run>(symbol(c"ebo_db_update_v1")?);
            let free = std::mem::transmute::<*mut c_void, Free>(symbol(c"ebo_db_free_v1")?);
            let close = std::mem::transmute::<*mut c_void, Close>(symbol(c"ebo_db_close_v1")?);
            let handle = open(path.as_ptr(), 0, std::ptr::null_mut());
            if handle.is_null() {
                return Err("cannot open surface journal".into());
            }
            Ok(Self {
                handle,
                query,
                update,
                free,
                close,
            })
        }
    }

    #[cfg(not(unix))]
    fn open(_: &str) -> Result<Self> {
        Err("Ebonest surface journal requires Unix".into())
    }

    fn run(&self, op: Run, text: &str) -> Result<Json> {
        let text = CString::new(text).map_err(err)?;
        // SAFETY: single owner, live handle, NUL-terminated argument. Each
        // result is parsed into owned JSON and freed once, including errors.
        let result = unsafe {
            let ptr = op(self.handle, text.as_ptr());
            if ptr.is_null() {
                return Err("empty Ebonest reply".into());
            }
            let result = serde_json::from_slice::<Json>(std::ffi::CStr::from_ptr(ptr).to_bytes());
            (self.free)(ptr);
            result.map_err(err)?
        };
        // Query diagnostics can quote input. Keep them out of server logs.
        result
            .get("ok")
            .cloned()
            .ok_or("Ebonest transaction failed".into())
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        // SAFETY: no operation outlives its borrow of this non-cloneable handle.
        unsafe { (self.close)(self.handle) }
    }
}

pub(super) struct Journal {
    db: Database,
    redacted: bool,
    key: Option<String>,
    head: String,
    revision: usize,
}

fn snapshot(call: &mut Caller<'_>, data: &Value, redacted: bool) -> Result<String> {
    let safe = if redacted {
        call("durable", vec![data.clone()]).map_err(|_| "durable projection required")?
    } else {
        data.clone()
    };
    // The surface input decoder supports signed integers, not floating point
    // or exact decimals. Do not silently change a numeric type after restart.
    fn portable(v: &Value) -> bool {
        match v {
            Value::Null | Value::Bool(_) | Value::Integer(_) | Value::String(_) => true,
            Value::List(values) => values.iter().all(portable),
            Value::Record(fields) => fields.values().all(portable),
            _ => false,
        }
    }
    if !portable(&safe) {
        return Err("journal requires losslessly portable shared data".into());
    }
    let json = app::encode(safe)?;
    let restored = app::decode(json.clone())?;
    if redacted {
        let again =
            call("durable", vec![restored]).map_err(|_| "cannot restore durable projection")?;
        if app::encode(again)? != json {
            return Err("durable projection must be idempotent".into());
        }
    }
    Ok(json.to_string())
}

impl Journal {
    pub(super) fn start(
        call: &mut Caller<'_>,
        data: &mut Value,
        uploads: bool,
    ) -> Result<Option<Self>> {
        let Some(path) = std::env::var_os("EBO_SURFACE_DB") else {
            return Ok(None);
        };
        let path = path.to_str().ok_or("invalid journal path")?;
        let dir = Path::new(path);
        if !dir.is_absolute() {
            return Err("expected absolute synthetic surface store path".into());
        }
        let redacted = std::env::var("EBO_SURFACE_REDACT").as_deref() == Ok("1");
        if uploads && !redacted {
            return Err("upload surfaces require EBO_SURFACE_REDACT=1 and durable(data)".into());
        }
        let key = std::env::var("EBO_SURFACE_KEY").ok();
        if let Some(token) = &key
            && (token.len() != 64 || !token.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err("expected 64 hex digits in EBO_SURFACE_KEY".into());
        }
        let initial = snapshot(call, data, redacted)?;
        // Refuse to open any pre-existing store other than our own. Bind the
        // marker to the initial synthetic input and projection mode.
        let marker = dir.join(".ebo-surface-v1");
        let pin = format!("{redacted} {:x}", Sha256::digest(initial.as_bytes()));
        let mut create = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut create, 0o700);
        let fresh = match create.create(dir) {
            Ok(()) => true,
            Err(e)
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    && !dir.is_symlink()
                    && fs::read_to_string(&marker).as_ref().ok() == Some(&pin) =>
            {
                false
            }
            Err(_) => return Err("expected fresh or matching synthetic surface journal".into()),
        };
        let mut journal = Self {
            db: Database::open(path)?,
            redacted,
            key,
            head: String::new(),
            revision: 0,
        };
        if fresh {
            journal.append(initial)?;
            fs::write(marker, pin).map_err(err)?;
        } else {
            journal.refresh(call, data)?;
        }
        Ok(Some(journal))
    }

    pub(super) fn revision(&self) -> usize {
        self.revision
    }

    pub(super) fn authorized(&self, req: &Request) -> bool {
        let Some(key) = &self.key else { return false };
        let Some(supplied) = header(req, "Authorization").and_then(|v| v.strip_prefix("Bearer "))
        else {
            return false;
        };
        supplied.len() == key.len()
            && supplied
                .bytes()
                .zip(key.bytes())
                .fold(0u8, |d, (a, b)| d | (a ^ b))
                == 0
    }

    pub(super) fn refresh(&mut self, call: &mut Caller<'_>, data: &mut Value) -> Result<()> {
        let result = self.db.run(
            self.db.query,
            "SELECT ?id WHERE { <urn:surface> <urn:surface:head> ?id } LIMIT 2",
        )?;
        let [row] = result["results"]["bindings"]
            .as_array()
            .ok_or("missing surface head")?
            .as_slice()
        else {
            return Err("expected one surface head".into());
        };
        let id = row["id"]["value"]
            .as_str()
            .ok_or("malformed surface head")?;
        if id == self.head && self.revision > 0 {
            return Ok(());
        }
        let nonce = id
            .strip_prefix("urn:surface:commit:")
            .ok_or("invalid commit")?;
        if nonce.len() != 32 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid commit".into());
        }
        // Immutable address, so a writer may advance the head between these
        // queries without mixing the revision and state of two snapshots.
        let result = self.db.run(self.db.query, &format!(
            "SELECT ?n ?json WHERE {{ <{id}> <urn:surface:revision> ?n ; <urn:surface:state> ?json }} LIMIT 2"
        ))?;
        let [row] = result["results"]["bindings"]
            .as_array()
            .ok_or("missing snapshot")?
            .as_slice()
        else {
            return Err("expected a single surface snapshot".into());
        };
        let term = |name: &str| {
            row[name]["value"]
                .as_str()
                .ok_or("malformed surface record")
        };
        let revision = term("n")?.parse::<usize>().map_err(err)?;
        if revision <= self.revision {
            return Err("nonmonotonic surface revision".into());
        }
        let json = term("json")?;
        let restored = app::decode(serde_json::from_str(json).map_err(err)?)?;
        if snapshot(call, &restored, self.redacted)? != json {
            return Err("invalid durable snapshot".into());
        }
        *data = restored;
        self.revision = revision;
        self.head = id.to_owned();
        Ok(())
    }

    pub(super) fn commit(&mut self, call: &mut Caller<'_>, next: &Value) -> Result<()> {
        self.append(snapshot(call, next, self.redacted)?)
    }

    fn append(&mut self, json: String) -> Result<()> {
        let mut bytes = [0u8; 16];
        fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .map_err(err)?;
        let id = format!("urn:surface:commit:{:032x}", u128::from_be_bytes(bytes));
        let n = self
            .revision
            .checked_add(1)
            .ok_or("surface revision exhausted")?;
        let literal = oxrdf::Literal::new_simple_literal(json);
        let head = "<urn:surface> <urn:surface:head>";
        let triples = format!(
            "{head} <{id}> . <{id}> <urn:surface:revision> {n} ; <urn:surface:state> {literal} ."
        );
        let update = if self.revision == 0 {
            format!("INSERT DATA {{ {triples} }}")
        } else {
            let old = &self.head;
            format!("DELETE {{ {head} <{old}> }} INSERT {{ {triples} <{id}> <urn:surface:previous> <{old}> }}
                     WHERE {{ {head} <{old}> }}")
        };
        self.db.run(self.db.update, &update)?;
        let check = format!("ASK {{ <{id}> <urn:surface:revision> {n} }}");
        if self.db.run(self.db.query, &check)?["boolean"] != true {
            return Err("stale journal writer".into());
        }
        self.revision = n;
        self.head = id;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_requires_stable_restart() {
        let mut growing = |_: &str, args: Vec<Value>| Ok(Value::List(args.into()));
        assert!(snapshot(&mut growing, &Value::Null, true).is_err());
        let mut redact = |_: &str, _: Vec<Value>| Ok(Value::Null);
        assert_eq!(
            snapshot(&mut redact, &Value::Integer(7), true).unwrap(),
            "null"
        );
        assert_eq!(
            snapshot(&mut redact, &Value::Integer(7), false).unwrap(),
            "7"
        );
    }

    #[test]
    #[ignore = "requires EBO_SURFACE_LIB pointing to a trusted Ebonest C library"]
    fn stale_head_cannot_publish_and_recovery_reads_the_winner() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || Journal {
            db: Database::open(tmp.path().to_str().unwrap()).unwrap(),
            redacted: false,
            head: String::new(),
            revision: 0,
            key: None,
        };
        let mut first = open();
        first.append("1".into()).unwrap();
        let mut stale = open();
        let mut unused = |_: &str, _: Vec<Value>| unreachable!();
        let mut value = Value::Null;
        stale.refresh(&mut unused, &mut value).unwrap();
        assert!(matches!(value, Value::Integer(1)));
        let original = json!({"description":"A \"quote\"\n→ <urn:a> ; \\ 日本語", "n": 2});
        first.append(original.to_string()).unwrap();
        assert!(stale.append("3".into()).is_err());
        assert_eq!(stale.revision(), 1);
        drop(first);
        drop(stale);
        let mut recovered = open();
        recovered.refresh(&mut unused, &mut value).unwrap();
        assert_eq!(app::encode(value).unwrap(), original);
        assert_eq!(recovered.revision(), 2);
    }
}
