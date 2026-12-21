//! A single forward request and, only when authorized, a single reverse
//! request. The server receives no file names or callbacks from the wire.
use super::{Execution, Frame, Grant, Model, Packet, Result, Tolerance, transport};
use std::io::{Read, Write};

fn verify(candidate: &Frame, reference: &Frame, tolerance: Tolerance) -> Result<()> {
    candidate.header().require(reference.header())?;
    tolerance.check(candidate.values(), reference.values())?;
    Ok(())
}

pub fn serve(
    model: &Model,
    grant: Option<&Grant>,
    encoding: super::Encoding,
    mut reader: impl Read,
    mut writer: impl Write,
) -> Result<()> {
    model.validate()?;
    if let Some(g) = grant {
        model.authorize(g)?;
    }
    let h = &model.expected;
    let features = Packet::read(&mut reader, Some(h))?.decode(Some(h))?;
    let tape = model.forward(&features, Execution::Reuse)?;
    let tolerance = Tolerance::for_dtype(model.precision);
    let full = model.forward(&features, Execution::Full)?;
    verify(tape.scores(), full.scores(), tolerance)?;
    tape.scores().encode_with(encoding)?.write(&mut writer)?;
    if let Some(g) = grant {
        let expected = model.cotangent_header(tape.scores())?;
        let incoming = Packet::read(&mut reader, Some(&expected))?.decode(Some(&expected))?;
        let gradients = tape.backward(&incoming, g)?;
        let reference = full.backward(&incoming, g)?;
        verify(&gradients.features, &reference.features, tolerance)?;
        verify(&gradients.parameters, &reference.parameters, tolerance)?;
        gradients
            .features
            .encode_with(encoding)?
            .write(&mut writer)?;
        gradients
            .parameters
            .encode_with(encoding)?
            .write(&mut writer)?;
    }
    end(reader)
}

/// A stream may contain several packets. A complete session must end
/// exactly at the last authorized packet.
pub fn end(mut reader: impl Read) -> Result<()> {
    if reader.read(&mut [0u8]).map_err(transport)? != 0 {
        return Err(transport("trailing data after the last authorized packet"));
    }
    Ok(())
}
