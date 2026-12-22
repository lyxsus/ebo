# Four numbers in one byte

Imagine a four-pixel image. Each pixel has four possible shades, from 0 to 3. A list would keep the values, but a reader of the file also needs to know how wide each cell is and where a new row begins. A **tensor** carries both the element type and the shape.

## Write the same image three ways

```ebo
pixels = UInt2[[0, 1], [2, 3]].
fromHex: UInt2[2, 2] = hex"e4".
fromText: UInt2[2, 2] = base64"5A==".
same = [pixels == fromHex, pixels == fromText].
size = [shapeOf(pixels), byteLength(pixels)].
```

Both comparisons give `true`. The shape is two rows by two columns. The cells occupy a single byte. On the right of `=`, the brackets in `UInt2[[…]]` enclose the actual pixels. In the annotation after `:`, the brackets describe the dimensions.

<!--visual:byte-->

**Try a change.** Replace the last pixel with `4`. An unsigned two-bit cell has only four possible values. Ebo refuses to squeeze a fifth value into it. Changing the type to `UInt3` also changes the wire format.

## Read part of the image

```ebo
pixels = UInt2[[0, 1], [2, 3]].
corner = pixels[1, 0].
left = toList(slice(pixels, 1, 0, 1)).
stripes = toList(pixels[[1, 0, 1]]).
```

Indices count from zero. `corner` is 2. The slice selects column zero along axis 1 and stops before column 1, preserving the two rows. The gather reads the second row, then the first and then the second again. Repetition is useful for both images and [routing information](packing.html#compose-a-route).

## When the array becomes a file

The [two-controller example](playground.html#binary/controller.ebo) stores 32 two-bit state values, 64 three-bit choices and eight 16-bit identifiers. That’s 8 + 24 + 16 = **48 data bytes**. The file also needs names, offsets and shapes.

M21 supports local SafeTensors files through the CLI. A packed element width travels as metadata alongside an unsigned byte array. A reader that only understands ordinary bytes can preserve the payload but needs the metadata to interpret it. Use the [file commands](#read-and-write) to export and compare a copy. The browser exercises the same values in source.

Continue to [packaging the controller](skills.html) or [compare a keyed table and a dense tensor](planning.html).
