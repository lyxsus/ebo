# Placement parity fixtures

The local CPU tests use one source per case across placements. For the
integer diamond, the test checks the exact result with one and two workers.
Both consume the same logical base value. The scheduler shares an Arc to the
packed value, and the trace can count completed base tasks. The float case
requires zero tolerance because every operation uses exactly representable
binary fractions. This policy applies only to this CPU fixture.

The projection case uses the existing Coordinator and Shard interfaces in
process. It checks grant refusal, preservation of the accepted projection
across retry, rejection of a late reply, and agreement with the query
reference after retry. This RDF query is a separate fixture. The distributed
scheduler accepts query projections and cannot execute the pure value plan
used for the integer and float cases.

The Coordinator exchanges Command and Fragment structs. It exposes no
transport encoder, frame lengths, or reusable value artifact identifiers.
Serializing these structs in the test would count test serialization instead
of worker traffic. Qualifying those metrics requires a controlled Ebonet
receipt for the same workload with payload bytes, framing bytes, and reuse
counts recorded separately.

Event::Lost records a missing request and triggers rerouting. It does not
cancel a running worker. The public parallel API returns a checked result
synchronously and exposes no cancellation or publication lifecycle. True
cancellation and effect authority for general value placement still need an
execution seam. The projection test checks that a late fragment cannot
advance the checkpoint before the accepted retry.
