; Fallback highlighting based on the Rust grammar. The Ebe language server supplies precise
; semantic tokens on top of this (enable them with `"semantic_tokens": "combined"`).

(line_comment) @comment
(block_comment) @comment

(string_literal) @string
(char_literal) @string
(escape_sequence) @string.escape

(integer_literal) @number
(float_literal) @number
(boolean_literal) @boolean

(primitive_type) @type.builtin
(type_identifier) @type
(field_identifier) @property

(function_item name: (identifier) @function)
(function_signature_item name: (identifier) @function)
(call_expression function: (identifier) @function)
(call_expression function: (field_expression field: (field_identifier) @function.method))
(call_expression function: (scoped_identifier name: (identifier) @function))

(parameter pattern: (identifier) @variable.parameter)
(self) @variable.special
(mutable_specifier) @keyword
(attribute_item) @attribute

[
  "as"
  "break"
  "const"
  "continue"
  "dyn"
  "else"
  "enum"
  "extern"
  "fn"
  "for"
  "if"
  "impl"
  "in"
  "let"
  "loop"
  "match"
  "pub"
  "return"
  "static"
  "struct"
  "trait"
  "type"
  "use"
  "where"
  "while"
] @keyword

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  ","
  ";"
  "::"
  "."
] @punctuation.delimiter
