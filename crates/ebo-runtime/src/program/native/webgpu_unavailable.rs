//! The explicit hardware request is unavailable in this lightweight build.
use super::{Function, Input, gpu::Answers};

pub struct Kernel {
    _unavailable: (),
}

impl Kernel {
    pub fn new(_: &Function) -> Result<Self, String> {
        Err("WebGPU backend is not enabled in this build".into())
    }

    pub fn launches(&self, _: usize) -> usize {
        0
    }

    pub fn run(&self, _: &[Vec<Input>]) -> Result<Answers, String> {
        Err("WebGPU backend is not enabled in this build".into())
    }
}
