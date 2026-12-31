-- Reduce the guards independently to reveal an opaque or stuck term.
#reduce ("?x".startsWith "?")
#reduce decide ("?x".utf8ByteSize < 2)
#reduce ([Ebo.Part.var "?x", Ebo.Part.name "urn:x:p"].contains (.var "?x"))
#reduce Ebo.checkedRule
  [(.var "?x", .name "urn:x:p", .var "?y"),
   (.var "?y", .name "urn:x:p", .var "?z")]
  (.var "?x", .name "urn:x:p", .var "?z")
#reduce program.answer Ebo.Host.unknown 24 0
#reduce program.candidate 24 0
#reduce program.answer Ebo.Host.unknown 1000 0
