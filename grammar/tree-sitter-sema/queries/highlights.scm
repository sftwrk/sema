; Syntax highlighting for Sema.
; Conventions: types are PascalCase identifiers, functions are snake_case.

; ---------------------------------------------------------------------------
; Comments / literals
; ---------------------------------------------------------------------------

(comment) @comment

(string) @string
(string_start) @string
(string_content) @string
(string_end) @string

; Escape sequences are not distinct nodes: the external scanner keeps escapes
; inside _string_content, so there is deliberately no @string.escape capture.

(interpolation) @string.special
(interpolation
  "{" @punctuation.special
  "}" @punctuation.special)

; Interpolated variables read as code, not string ({x}, {x:>8.2f}).
(interpolation
  expression: (identifier) @variable)

; `{expr:>8.2f}` format spec.
(format_specifier) @string.special

(number) @number

; Quantity literals (`250ms`, `1.5s`, §5.55) are numbers carrying a unit.
(quantity) @number

(true) @constant.builtin
(false) @constant.builtin

; ---------------------------------------------------------------------------
; Definitions & calls
; ---------------------------------------------------------------------------

(function_definition
  name: (identifier) @function)

(agent_definition
  name: (identifier) @function)

(circuit_definition
  name: (identifier) @function)

(def_signature
  name: (identifier) @function)

(ported_function
  name: (identifier) @function)

(provide_definition
  name: (identifier) @function)

(template_definition
  name: (identifier) @function)

(equation_definition
  name: (identifier) @function)

; A theorem names a proposition rather than a value, but it is still a named,
; parameterized declaration, so it reads like its `equation` sibling.
(theorem_definition
  name: (identifier) @function)

(law_clause
  name: (identifier) @property)

(call
  function: (identifier) @function.call)

(call
  function: (attribute
    attribute: (identifier) @function.method))

(decorator
  "@" @punctuation.special
  name: (dotted_name (identifier) @function.macro))

(keyword_argument
  name: (identifier) @variable.parameter)

; Clause keys: the budget vocabulary (§5.54) and supervise restart/heal knobs.
(budget_key) @variable.parameter
(restart_key) @variable.parameter
(heal_key) @variable.parameter

(parameter
  name: (identifier) @variable.parameter)

(attribute
  attribute: (identifier) @property)

(field_definition
  name: (identifier) @property)

(collector_field
  name: (identifier) @property)

(config_field
  name: (identifier) @property)

(inject_field
  name: (identifier) @property)

(arg_item
  name: (identifier) @property)

; ---------------------------------------------------------------------------
; Types
; ---------------------------------------------------------------------------

(type) @type
(generic_type
  name: (dotted_name (identifier) @type))

; Unit expressions in `Quantity[m^2/s]` (§5.55) are part of the type.
(unit_expression) @type

(struct_definition
  name: (identifier) @type)

(enum_definition
  name: (identifier) @type)

(event_definition
  name: (identifier) @type)

(policy_definition
  name: (identifier) @type)

(context_definition
  name: (identifier) @type)

(protocol_definition
  name: (identifier) @type)

(collector_definition
  name: (identifier) @type)

(args_definition
  name: (identifier) @type)

(config_definition
  name: (identifier) @type)

(component_definition
  name: (identifier) @type)

(container_definition
  name: (identifier) @type)

; PascalCase identifiers read as types (structs, enums, events, policies).
((identifier) @type
  (#match? @type "^[A-Z]"))

; SCREAMING_CASE identifiers read as constants.
((identifier) @constant
  (#match? @constant "^[A-Z][A-Z_0-9]+$"))

; ---------------------------------------------------------------------------
; Keywords
; ---------------------------------------------------------------------------

(modifier) @keyword

[
  "def" "operator" "struct" "enum" "trait" "impl" "return" "yield" "pass" "break"
  "continue" "if" "elif" "else" "while" "loop" "until" "max_iters" "for" "in"
  "match" "case" "with" "mut" "from" "import" "as" "lambda" "equation" "theorem"
] @keyword

[
  "and" "or" "not" "xor" "bitnot" "is"
] @keyword.operator

[
  "model" "agent" "circuit" "policy" "monitor" "sem" "assure" "template" "bridge"
  "event" "subscriber" "supervise" "test" "service" "protocol" "collector"
  "container" "component" "provide" "context" "args" "config" "native"
  "ported" "pub" "scope" "emit" "expect" "except" "text" "role" "breakpoint"
  "when" "attach" "validate" "spawn" "parallel" "stream" "inject"
] @keyword

[
  "require" "ensure" "invariant" "check" "budget" "use" "symbol" "law"
  "by" "where" "coerce" "solve" "var" "constraint"
] @keyword

[
  "allow" "forbid" "cap" "examples" "deny" "justification"
] @keyword

[
  "restart" "fallback" "heal" "rollout" "capture" "on" "handle"
  "state" "slot" "transition" "replace" "retention"
] @keyword

[
  "on_error" "export" "mode" "source" "prefix" "env" "cli" "lifetime" "named"
  "bind" "expose" "deps" "link" "checksum" "timeout" "begin" "end" "at"
] @keyword

[
  "map" "filter" "find" "any" "all" "reduce" "ordered" "unordered" "stable"
  "limit" "chunk"
] @keyword

[
  "bronze" "silver" "gold" "yaml" "json" "toml" "ring" "local" "fail_fast"
  "collect" "skip" "conformal_martingale" "alpha" "drifted" "undecided"
] @constant.builtin

(collector_mode) @constant.builtin
(lifetime) @constant.builtin

(wildcard_pattern) @constant.builtin

; ---------------------------------------------------------------------------
; Operators & punctuation
; ---------------------------------------------------------------------------

[
  "+" "-" "*" "/" "%" "//" "==" "!=" "<" "<=" ">" ">=" "~=" "|>" "=>" "->"
  "=" "|" "!" "?" "&" "^" "<<" ">>"
  "+=" "-=" "*=" "/=" "//=" "%="
] @operator

; Semantic sigil family (§5.30).
[
  "~!=" "~<" "~>" "~<=" "~>=" "~+" "~-" "~in" "~and" "~or" "~xor" "~not" "~["
] @operator

; Ergonomics: spread / variadic markers (§5.29).
[
  "..." "**"
] @operator

; Equation math operators (§5.28); Unicode codepoints match grammar/math.ebnf.
[
  ":=" ".." "_" "\\"
  "¬" "²" "×" "＋" "÷" "Δ" "Π" "Σ" "⇒" "⇔" "∀" "∂" "∃" "∇" "∈" "∉"
  "∘" "√" "∛" "∞" "∧" "∨" "∩" "∪" "∫" "∮" "≠" "≤" "≥" "⊂" "⊆"
  "⊕" "⊗" "⊙" "⋂" "⋃" "⟨" "⟩" "‖" "→"
] @operator

[
  "(" ")" "[" "]" "{" "}"
] @punctuation.bracket

[
  "," ":" ";" "."
] @punctuation.delimiter

(effect_row
  (effect
    name: (dotted_name) @function.builtin))

(effect_row
  "!" @punctuation.special)

(foreign_text) @string.special

; Semantics guards read as builtin calls.
((call
  function: (identifier) @function.builtin)
  (#eq? @function.builtin "semantics"))

; ---------------------------------------------------------------------------
; New syntax (§5.28–§5.30)
; ---------------------------------------------------------------------------

; The `semantic` namespace (§5.30) — `semantic.<verb>(...)`.
((attribute
  object: (identifier) @namespace)
  (#eq? @namespace "semantic"))

; Generic type parameters (§5.29) read as types.
(type_parameter (identifier) @type)

; `lambda x, y:` parameters (§5.29).
(lambda_keyword_parameters (identifier) @variable.parameter)

; Equation ASCII quantifier / operator spellings (§5.28) read as keywords.
((eq_item (identifier) @keyword.operator)
  (#any-of? @keyword.operator
    "forall" "exists" "sum" "prod" "integral" "grad" "jacobian" "hessian"
    "argmin" "argmax" "min" "max" "sup" "inf" "lim" "iff" "implies" "union"
    "intersect" "setminus" "subject" "to"))

; Symbolic-algebra CAS verbs inside equations (§5.31).
((eq_item (identifier) @function.builtin)
  (#any-of? @function.builtin
    "sym" "simplify" "expand" "diff" "factor" "solve" "subst"))
