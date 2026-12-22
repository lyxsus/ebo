# Values you can pass around

A café sells packs of beans. You already know how to double a price. Can the same program wait for the price, accept a different pricing rule or describe what its input should be?

## Name a value

```ebo
packs = 3.
price = 7.
total = packs * price.
```

The result is **21**. A name has one definition in its scope. You can write `total` first and put the two inputs below it. Ebo resolves the references before evaluating them. A cycle that needs its own answer to start has no such ordering.

The period ends the definition. `=` gives a name its meaning. `==` asks whether two expressions agree. [Why use separate signs?](why-code.html#why-two-equals-signs)

## Give the rule a parameter

```ebo
invoice(price: Int, count: Int): Int = price * count.
regular = invoice(7, 3).
bulk = invoice(6, 10).
```

Read the first line as a promise. Given two integers, this function returns an integer. Remove the annotations to get `invoice(price, count) = price * count.` The two calls still produce **21** and **60**. Add a bad input like `"seven"` to see where an annotation helps.

## Pass a function

```ebo
priceWith(fee)(base) = base + fee.
pickup = priceWith(0).
delivery = priceWith(2).
quotes = map(delivery, [7, 9, 12]).
```

`priceWith(2)` returns a function that remembers the fee. `map` applies it to each list item. You should see **[9, 11, 14]**. Change `delivery` to `pickup` in the last line.

## Leave a value open

```ebo
charge = ?packs * ?price.
quote = reduce(charge, price: 7).
total = reduce(quote, packs: 3).
```

The intermediate quote still mentions `?packs`. That is useful output. You can store a formula and fill in the remaining value later. [Solving](solving.html) goes further by asking which values satisfy a condition.

## Pass a type

```ebo
orText(t: Type): Type = t | String.
Label = orText(Int).
shelf: Label = 17.
note: Label = "out of stock".
```

`orText` receives a type and builds a new one. The same definition syntax works because a type is a value that describes an obligation. Replace the note with `true`. Neither branch covers a Boolean.

Values, questions and types share expression syntax. What you can **do** depends on what you supply. Multiplication needs numbers, `match` needs a snapshot and a pattern, and a class check needs a view in which to look for evidence.
