; Colours for Ayu. The grammar gives tokens; what a name is, its neighbours say.
; A node has one capture at most, so a viewer need not choose between two.

(comment) @comment
(doc_comment) @comment.documentation

(string_content) @string
(string ["\"" "t\""] @string)
(escape) @string.escape
(interpolation ["${" "}"] @punctuation.special)
(splice ["${" "}"] @punctuation.special)
(char) @string

(integer) @number
(float) @number
(boolean) @constant.builtin

(type_identifier) @type
(hole) @attribute

[
  "fn" "pub" "let" "var" "if" "else" "match" "while" "for" "in" "return"
  "break" "continue" "with" "requires" "ensures" "invariant" "decreases"
  "where" "spawn" "school" "select" "struct" "enum"
] @keyword

(operator) @operator

; A name before its arguments: a function's declaration, a call, a method call.
((identifier) @function . (parens))

; A generic function's declaration: `fn id[T](x: T)`.
("fn" . (identifier) @function . (brackets))

; Words that are keywords only in their place.
((identifier) @keyword . (string)
  (#any-of? @keyword "import" "test"))
((string) . (identifier) @keyword
  (#eq? @keyword "as"))
((identifier) @keyword . [(type_identifier) (brackets)]
  (#any-of? @keyword "impl" "trait" "capability" "derives" "newtype" "type" "extern"))
((identifier) @keyword . "fn"
  (#eq? @keyword "extern"))
((identifier) @variable.builtin
  (#eq? @variable.builtin "self"))
