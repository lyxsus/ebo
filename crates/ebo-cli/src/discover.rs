//! `ebo learn discover` runs in `lang/discover.ebo`, on the same host as
//! synthesis.
use crate::{app::Result, synthesize::program};

pub fn run(args: Vec<String>) -> Result<bool> {
    program("discover", &args)
}
