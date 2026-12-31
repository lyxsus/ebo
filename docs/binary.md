# Binary values and native tensors

Ebo can keep a dense table in readable source, an inline buffer or a local
[SafeTensors file](https://github.com/huggingface/safetensors#format).
The same operations work for all three. The evaluator never converts the
table to RDF triples. Use keyed relations for graph axes and semiring
operations. A dense tensor stores ordered, rectangular data.

```ebo
a = UInt2[[0,1],[2,3]].
b: UInt2[2,2] = base64"5A==".
c: UInt2[2,2] = hex"e4".
check = [a == b, b == c, a[1,0], toList(c[[1,0,1]])].
```

This returns `[true, true, 2, [[2, 3], [0, 1], [2, 3]]]`. Try
[the tensor example](../examples/binary/tensors.ebo) and
[the two-controller program](../examples/binary/controller.ebo).

## Read and write

Use a fresh output directory. Export evaluates just the requested bindings
with local, checked execution. Inspection and roundtrip validate the binary
format without evaluating code. The output commands refuse existing files.

```sh
cargo build --locked
mkdir -p target
out=$(mktemp -d target/ebo-tensors.XXXXXX)
target/debug/ebo model tensor export examples/binary/controller.ebo "$out/model.safetensors" states orders identifiers
target/debug/ebo model tensor inspect "$out/model.safetensors"
target/debug/ebo model tensor roundtrip "$out/model.safetensors" "$out/copy.safetensors"
cmp "$out/model.safetensors" "$out/copy.safetensors"
target/debug/ebo model tensor inline "$out/model.safetensors" states
cat > "$out/read.ebo" <<'EOF'
{ UInt2, UInt3 } = std::types.
{ toList } = std::tensor.
model = src::"./model.safetensors".
states: UInt2[2,4,4] = model::states.
orders: UInt3[2,4,4,2] = model::orders.
test = [states[0,0,0],toList(orders[0,0,0]),model::identifiers[0]].
EOF
target/debug/ebo run --checked --json --select test "$out/read.ebo"
```

The output is `[0, [2, 3], 26929]`. A plain export name uses ordinary module
selection. A dotted key can use `model::("layer.0.weight")`. Only bare Ebo
identifiers become declarations. Keys cannot inject statements.
Binary imports use the existing local project boundary. The native host
hashes and copies the file once into an anonymous snapshot and maps that
snapshot read-only. The copy of a `.safetensors` file may begin with up to
seven padding bytes, which align its tensors and are not part of its bytes or
hash. This takes file-sized temporary storage. Mapping is
lazy and drops with the last view. Validation reads the header, boolean
payloads and packed padding. Subsequent host writes cannot invalidate
the view. In-memory hosts supply bytes directly through `Source::binary`.

## Value contract

| Form | Meaning |
| --- | --- |
| `Bytes`, also spelled `Buffer` | Immutable bytes. Construct with `hex"ff00"`, `base64"/wA="` or call `fromHex` or `fromBase64` on a string. Convert with `toHex` and `toBase64`. |
| `Tensor` | A dense tensor of any rank. `tensor("Int8", [], hex"ff")` is a scalar. |
| `x: Int3[2,2] = rows.` | Validate exact dimensions, range and rectangularity or interpret an exact-length buffer. An existing tensor must match exactly. Earlier parameters can supply dimensions. |
| `Int3[[1,2],[-4,3]]` | Infer shape from the literal. In a value position the brackets contain elements. In a contract they contain dimensions. A local binding shadows the constructor. |
| `tensor("UInt8", xs)` | Infer dimensions from a nested list. The three-argument form takes an explicit shape followed by the value or buffer. |
| `x[i,j]` | Zero-based `x[i][j]`. Scalar prefix indices remove axes. A shorter prefix yields a shared view. List and byte indexing also work. |
| `x[ids]`, `gather(x,ids)` | Select rows in order with repetition. A third argument to `gather` selects a tensor axis. |
| `slice(x,lo,hi)` | Half-open first-axis view, with no negative indices or clipping. `slice(x,axis,lo,hi)` can copy an interior axis. |
| `reshape(x,dims)`, `concat(a,b)` | Reshape keeps the element count. Concatenation requires matching dtypes and trailing axes. |
| `shapeOf(x)`, `dtype(x)`, `byteLength(x)` | Dimensions, canonical element spelling and storage size, including final padding. |
| `tensorBytes(x)`, `toList(x)` | Export canonical bits or explicitly materialize ordinary Ebo values. |

A tensor is row-major. The first element starts at the least significant bit
of byte zero. Consecutive fields have no gaps. The last byte has zero high
padding. Signed integers use two's complement. `Int1` through `Int64` and
`UInt1` through `UInt64` are supported. `Bool` is one byte (0 or 1), `Bit`
is one packed boolean. Floating formats are `Float16`, `BFloat16`, `Float32`
and `Float64`. Numeric construction rounds through binary64 and rejects
nonfinite results. Half precision scalar access widens to Float32.
Byte construction, equality, slicing, gathering and export preserve bit
patterns, including NaNs and signed zeros. Nonfinite scalar evaluation fails
explicitly. For exact import use bytes. Empty axes are valid. List conversion
allows 1,048,576 entries including nested lists. A gather from a tensor may return
as many elements as one array may hold, and a gather from a list 1,048,576. Nested source conversion
has a separate depth bound of 128. Tensor storage itself has no fixed rank.

SafeTensors uses ordinary dtypes for native widths and boolean bytes.
For each packed tensor, a one-dimensional U8 carrier holds its bytes.
The string metadata field `ebo.packed.v1` encodes a JSON object mapping
carrier names to `{"dtype":"UInt3","shape":[2,4,4,2]}` descriptors.
Other readers see the packed bytes. Removing the metadata loses the
logical interpretation. Duplicate names, unsupported formats, inconsistent
lengths, holes, overlap and nonzero padding are errors. Roundtrip preserves
the entire original file. Export writes deterministic headers and fresh
metadata, so file identity and tensor equality are distinct observations.

The static checker validates closed annotated literals without running user
code. Dynamic contracts emit checked evidence at evaluation. CLI previews
show at most 16 tensor elements. The language server includes up to 12 in
hovers when open-document evaluation is enabled. It never opens a binary
file from a hover. Inline binary literals belong to programs, outside the
inert RDF dataset grammar.

## Acceptance

The [reference source](../crates/ebo-cli/tests/fixtures/e183/skill.ebo)
is the 1,109-byte E183 extract from run `20261221T223200Z-d74849`.
Its SHA-256 is `7daadeeab42a769c6705d2297886b95c6063b9a154f78704b6eddfaf45940c3e`.
Read both controllers for every state pair and event. Tests compare all
64 next states and four-action sequences for literal, inline and mapped
storage. State tables take 8 bytes, action tables 24 and identifiers 16.
The 384-byte SafeTensors export includes 336 bytes of header and framing.
The operation bank and program remain external to that file.

```sh
cargo test --locked -p ebo-binary
cargo test --locked -p ebo-cli --test binary --test lsp
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo binary
```
