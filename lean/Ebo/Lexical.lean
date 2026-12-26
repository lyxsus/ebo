import Ebo.Rdf

namespace Ebo

namespace Rdf.Lexical

/-- Check lexical forms, without normalizing any literal used as an RDF key. -/
private def unsigned : List Char → List Char
  | '+' :: cs | '-' :: cs => cs
  | cs => cs

private def digits (cs : List Char) : Bool := !cs.isEmpty && cs.all Char.isDigit

private def decimal (cs : List Char) : Bool :=
  let cs := unsigned cs
  let left := cs.takeWhile Char.isDigit
  match cs.drop left.length with
  | [] => !left.isEmpty
  | '.' :: right => (!left.isEmpty || !right.isEmpty) && right.all Char.isDigit
  | _ => false

private def floating (text : String) : Bool :=
  let mantissa := text.data.takeWhile fun c => c != 'e' && c != 'E'
  let hasExponent := match text.data.drop mantissa.length with
    | [] => true
    | _ :: exponent => digits (unsigned exponent)
  ["INF", "-INF", "NaN"].contains text || (decimal mantissa && hasExponent)

private def integral (text datatype : String) : Bool :=
  let cs := unsigned text.data
  bif !digits cs then false else
  let zero := cs.all (· == '0')
  let neg := text.startsWith "-" && !zero
  -- Remove leading zeroes before checking fixed-size bounds. In particular
  -- negative zero has the same unsigned range as zero.
  let magnitude := cs.dropWhile (· == '0')
  let fits (lo hi : Int) : Bool :=
    bif decide (magnitude.length > 20) then false else
    let n : Int := (magnitude.foldl (fun n c => 10 * n + (c.toNat - 48)) 0 : Nat)
    let i := bif neg then -n else n
    decide (lo ≤ i ∧ i ≤ hi)
  if datatype = xsd "integer" then true
  else if datatype = xsd "positiveInteger" then !neg && !zero
  else if datatype = xsd "negativeInteger" then neg
  else if datatype = xsd "nonPositiveInteger" then neg || zero
  else if datatype = xsd "nonNegativeInteger" then !neg
  else if datatype = xsd "byte" then fits (-128) 127
  else if datatype = xsd "short" then fits (-32768) 32767
  else if datatype = xsd "int" then fits (-2147483648) 2147483647
  else if datatype = xsd "long" then fits (-9223372036854775808) 9223372036854775807
  else if datatype = xsd "unsignedByte" then fits 0 255
  else if datatype = xsd "unsignedShort" then fits 0 65535
  else if datatype = xsd "unsignedInt" then fits 0 4294967295
  else if datatype = xsd "unsignedLong" then fits 0 18446744073709551615
  else false

/-- Mirrors datatype.rs: unsupported datatypes are reported as not well formed. -/
def typed (text datatype : String) : Bool :=
  if datatype = xsd "string" then true
  else if datatype = xsd "boolean" then ["true", "false", "1", "0"].contains text
  else if datatype = xsd "decimal" then decimal text.data
  else if datatype = xsd "double" ∨ datatype = xsd "float" then floating text
  else integral text datatype

end Rdf.Lexical

end Ebo
