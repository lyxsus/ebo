# Read one API operation from its contract

A parts shop publishes an OpenAPI 3.1 contract. [main.ebo](main.ebo) reads it,
plans one GET request, checks the reply and maps it to the same offers that
[stock.ebo](stock.ebo) holds as RDF. The question at the end, which offers are
in stock in euros, never asks where the offers came from.

From the Ebo checkout, serve the sample reply and run the program.

```sh
python3 -m http.server 8931 --bind 127.0.0.1 --directory integration/openapi &
ebo app io integration/openapi/main.ebo '"tbilisi"' \
  --grant Read contract integration/openapi/shop.json \
  --grant Get 'https://parts.example/v1/shops/tbilisi/offers?limit=50' http://127.0.0.1:8931/offers.json \
  --record offers.jsonl
ebo app io integration/openapi/main.ebo '"tbilisi"' --replay offers.jsonl
```

The last line reports the kit at 20.5 euros and `"sameAsRdf":true`. The program
chooses the address from the contract. The host decides whether that exact
address may be read and where it leads, so a contract cannot grant access.
The replay repeats the answer without a grant or a network.

## What is checked

| Step | Refused, with the reason |
| --- | --- |
| Contract | A changed file, because the mapping was written for the pinned one |
| Operation | A missing or repeated ID, any method except GET, request bodies, security and server variables |
| Schema | Every keyword that [contract.ebo](contract.ebo) does not enforce, and references outside the document |
| Inputs | Missing, unknown or out of range values, and characters that would need escaping |
| Mapping | A number without a unit that the contract requires or [offers.ebo](offers.ebo) states |
| Reply | Each place that breaks the schema, such as `value[0].price: below the minimum` |

All but the last happen before any request is made. A missing `available` is an
error, `null` means that the shop has not counted, and zero means none are left.
The view keeps the last two apart.

Run the cases with `ebo test integration/openapi/tests.ebo`.

## Limits

The supported schema keywords are `type`, `properties`, `required`, `items`,
`enum`, `const`, a Boolean `additionalProperties`, local `$ref` and the bounds
on numbers, lengths and item counts. `format` is a note and is not checked.
There is no paging, authentication or `allOf`, `anyOf` and `oneOf`. The unit
check looks for a declared unit. It cannot tell whether a price includes tax.
A passing reply fits the contract, which does not make it true.
