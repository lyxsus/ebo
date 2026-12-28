# Typed read descriptor boundary

This isolated fixture documents the E01 surface. A prepared request is inert,
then the host checks its existing authorization policy before dispatch. Replies
carry a request identity and a runtime reply tag. A recorded receipt can be
consumed only for the matching request and does not dispatch again. Errors from
the host callback are propagated for the existing continuation to handle.

The Ebo continuation contract remains the one in `src::steps`: the host resumes
with the original step state and either a successful answer or its failure
message. No new Ebo keyword or transport is introduced here.

The Rust conformance tests live in `crates/ebo-runtime/tests/effect_descriptors.rs`.
Registration in `program/mod.rs`, static host dispatch, and integration into the
Ebo command runner remain serialized owner work after the existing A01/G01
dependencies. This directory deliberately has no package manifest or lockfile
entry.
