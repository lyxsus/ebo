# Applications in Ebo

Build with `cargo build --locked -p ebo-cli`. From this directory, set
`ebo=../../target/debug/ebo`. All examples use the native Ebo CLI.

| Source | Command | Expected |
| --- | --- | --- |
| [Arithmetic](arithmetic.ebo) | `$ebo apply arithmetic.ebo double '[21]'` | 42 |
| [Ledger](ledger.ebo) | `$ebo apply ledger.ebo balance @orders.json` | 475 cents |
| [Orders](events.ebo) | `$ebo app stream events.ebo price 3 --replies rates.json < events.jsonl` | 250, 225, 375 in order |
| [Cost](cost.ebo) | `$ebo inspect profile cost.ebo quote '[[3,2],[10,4]]'` | 36 and 240, checked twice |
| [Stock](inventory.ebo) | `$ebo app state inventory.ebo /tmp/ebo-example-new` | 10 available in a fresh store |
| [Starter](starter.ebo) | `$ebo test starter.ebo` | 2/2 |

Use a private scratch directory for persisted state. Every successful
transition records its request and view, including any sensitive fields.
The HTTP host binds to loopback and assumes trusted local clients.

## Move a program

```sh
$ebo package build arithmetic.ebo arithmetic.json
$ebo package invoke arithmetic.json double '[9]'
```

The result is 18. The two Ebo modules travel together. Keep the bundle
private when its source includes confidential data. A successful invocation
checks the supplied input. It does not certify a bundle's origin.

The [application tests](../../crates/ebo-cli/tests/general.rs) cover the
command paths and rejection cases. Run `cargo test --locked -p ebo-cli --test general`.

## Inspect and distribute a cart

Run from the repository root.

```sh
target/debug/ebo inspect coverage integration/general/cart.ebo
printf 'step\nstack\ncontinue\n' | target/debug/ebo inspect debug integration/general/cart.ebo total '[[4,-1]]'
cargo build --release --locked -p ebo-cli
sh scripts/install.sh "$HOME/.local"
```

Expect two passing checks and a final total of three. See the [tool guide](../../website/guides/cli.md) for list shrinking and breakpoints. Try [accounts](accounts.ebo) and the [C host](embed.c) with the [service guide](../../website/guides/live.md).
