//! Pinned, verified, read-free remote CPU execution. See docs/remote.md.
mod remote;

#[global_allocator]
static MEMORY: ebo_runtime::memory::Counted = ebo_runtime::memory::Counted;

fn main() -> std::process::ExitCode {
    if let Err(error) = remote::run() {
        eprintln!("{error}");
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}
