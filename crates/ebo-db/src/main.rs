//! `ebo-db`: a SPARQL server whose database is written in Ebo. The Ebo source
//! is in `integration/database`; its README says what this host does.

#[global_allocator]
static MEMORY: ebo_runtime::memory::Counted = ebo_runtime::memory::Counted;

fn main() {
    if let Err(e) = ebo_runtime::memory::configure(None)
        .map_err(|e| e.to_string())
        .and_then(|()| ebo_db::command())
    {
        eprintln!("ebo-db: {e}");
        std::process::exit(1);
    }
}
