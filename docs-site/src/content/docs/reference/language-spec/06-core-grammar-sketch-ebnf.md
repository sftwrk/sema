---
title: "§6. Core grammar sketch (EBNF)"
description: "Sema language specification — §6 Core grammar sketch (EBNF)."
sidebar:
  order: 60
---
> Generated from `docs/LANGUAGE.md` §6. This is the normative specification; for a guided tour see the Language and Neurosymbolic sections. Citation keys like `05 §4.4` resolve on [Citations & Sources](/reference/citations/).

Illustrative excerpt of the reference PEG, restricted to the constructs above (full grammar is
a toolchain artifact; the tree-sitter grammar and the constrained-decoding GBNF are
co-maintained with a CI drift check against it — single-sourcing is not a commitment,
TOOLCHAIN.md D8 — [12 §8](https://github.com/Xpitfire/sema/blob/main/docs/research/12-syntax-dx.md)). Soft keywords marked `?`.

**Non-runnable foreign/signature sketch.** EBNF grammar, a foreign meta-language specification rather than executable Sema.

```text
file            = { statement } ;
statement       = import_stmt | ported_import | native_import | def | ported_def
                | agent_decl | circuit_decl | operator_decl | bridge_decl
                | template_decl | context_decl | args_decl | config_decl
                | container_decl | component_decl | provide_decl | collector_decl
                | struct | enum_decl | trait_decl | impl_decl
                | model_decl | policy_decl | policy_attach | service_decl
                | monitor_decl | protocol_decl | supervise | event_decl
                | subscriber_decl | sem_decl | assure_decl | test_decl
                | equation_decl | equation_stmt | theorem_decl | solve_stmt
                | if_stmt | while_stmt | loop_until_stmt | for_stmt
                | match_stmt | with_stmt | expect_stmt | scope_block
                | pub_binding | simple_stmt ;
                  (* `supervise` and `scope:` are executable-body statements:
                     at top level nothing runs them, so a top-level
                     `supervise Name:` / `scope:` suite is rejected. *)
pub_binding     = "pub"? IDENT [ ":" type ] "=" expr NEWLINE ;
                  (* top level only (§5.18, D158): exports a module-level
                     binding, e.g. `pub k_B = physical_constant("k_B")`;
                     importers bind it after its module's top level ran.
                     `pub` on any other statement is a parse error. *)

import_stmt     = [ "pub"? ] ( "import" qualified_name [ "as" IDENT ]
                | "from" qualified_name "import" IDENT [ "as" IDENT ]
                  { "," IDENT [ "as" IDENT ] } ) NEWLINE ;

struct          = [ "pub"? ] "struct" IDENT [ type_params ] [ "(" trait_list ")" ] ":" NEWLINE INDENT
                  { field_decl | contract_clause | sem_decl | def | const_bind } DEDENT ;
enum_decl       = [ "pub"? ] "enum" IDENT [ type_params ] [ "(" trait_list ")" ] ":" NEWLINE INDENT
                  { variant_decl | sem_decl | def } DEDENT
                | "enum" IDENT ":" IDENT { "|" IDENT } ;            (* inline sugar *)
type_params     = "[" type_param { "," type_param } "]" ;           (* generics, erased §5.29 *)
type_param      = IDENT [ ":" IDENT { "+" IDENT } ] ;               (* optional trait bounds §3.9 *)
variant_decl    = IDENT [ "(" params ")" ] NEWLINE ;
trait_decl      = [ "pub"? ] "trait" IDENT [ "(" trait_list ")" ] ":" NEWLINE INDENT
                  { def_sig | def | law_clause | sem_decl | "sem"? STRING NEWLINE } DEDENT ;
                  (* "(" trait_list ")" = supertraits; `def_sig` = required method,
                     `def` (with a block) = default (provided) method, §3.9 *)
law_clause      = "law" IDENT ":" expr NEWLINE ;
impl_decl       = "impl" IDENT "for" type ":" NEWLINE INDENT { def } DEDENT ;
trait_list      = IDENT { "," IDENT } ;
const_bind      = IDENT "=" expr NEWLINE ;
field_decl      = IDENT ":" type [ "=" expr ] [ "sem" STRING ] [ "where" expr ]
                  [ "coerce" "by" qualified_name ] [ "named" STRING ] NEWLINE ;
                  (* Clause ORDER is fixed — each clause is accepted only in
                     this position, so `x: int sem "d" = 3` is a parse error
                     while `x: int = 3 sem "d" where value > 0 coerce by f
                     named "q"` parses. *)

def             = { decorator } [ "pub"? ] [ "simulate" ] [ "stream"? ] [ "mut"? ]
                  "def" IDENT [ type_params ] "(" [ params ] ")" [ "->" type ]
                  effects_by ":" block ;
agent_decl      = { decorator } [ "pub"? ] "agent" IDENT [ type_params ]
                  "(" [ params ] ")" [ "->" type ] effects_by ":" block ;
circuit_decl    = { decorator } [ "pub"? ] "circuit" IDENT [ type_params ]
                  "(" [ params ] ")" [ "->" type ] [ "!" effect_row ]
                  ":" block ;
                  (* No `by`: a circuit orchestrates and never binds a model
                     itself, so `by` on a circuit head is a parse error. *)
effects_by      = [ "!" effect_row ] [ "by" expr ]
                | "by" expr "!" effect_row ;
                  (* The effect row and the model binding, in either order,
                     each at most once. `by X` names a declared `model X =
                     model(...)` binding the module declares or imports, or a
                     `models.<capability>` seam (§5.6, D-4). *)
params          = param { "," param } ;
param           = [ "*" | "**" ] IDENT [ ":" type ] [ "=" expr ] ;   (* *args / **kwargs §5.29 *)
(* `pub` is REJECTED on `operator` and on `theorem`: neither binds an
   importable name, so a visibility marker would mean nothing (§5.18
   Granularity). Every other declaration kind below accepts it. *)
operator_decl   = { decorator } [ "simulate" ] "operator" operator_token
                  "(" [ params ] ")" [ "->" type ] effects_by ":" block ;
operator_token  = "+" | "-" | "*" | "/" | "//" | "%" | "&" | "|" | "^" | "<<"
                | ">>" | "==" | "~=" ;
                  (* Overloads a built-in operator token only; custom infix
                     operators (`operator infix "…" precedence …`) are a parse
                     error: no expression form can invoke one. *)
block           = simple_line NEWLINE                              (* inline suite: one statement *)
                | NEWLINE INDENT { contract_clause | statement } DEDENT ;
contract_clause = ( "require" | "ensure" | "invariant" ) expr NEWLINE
                | "check" expr NEWLINE
                | "sem"? STRING NEWLINE
                | "budget" budget_kw { "," budget_kw } NEWLINE
                | "use" ( "template" call_expr | "context" call_expr
                        | "tools" "[" [ expr { "," expr } ] "]" ) NEWLINE ;
                  (* `budget` and `use` are callable clauses: top-level lines
                     of an agent, a circuit (`budget` only), a simulate def, a
                     `def … by m`, or a simulate operator. Anywhere else
                     (a plain def, a nested block) they are rejected. *)
budget_kw       = ( "model_calls" | "tokens" | "agent_calls" | "spawn_depth"
                  | "time" ) "=" expr ;
                  (* The one budget vocabulary (§5.54 Budgets), shared with
                     `with budget(...)` and the std.agents `Budget` record. One
                     clause per agent/circuit/simulate def; each key at most
                     once; an absent key is uncapped. `time` takes a duration
                     (`time=90s`), every other key a non-negative integer
                     constant expression; a `simulate def` accepts only
                     `model_calls`, `tokens`, `time`. *)

if_stmt         = "if" expr ":" block { "elif" expr ":" block }
                  [ "else" ":" block ] ;
while_stmt      = "while" expr ":" block ;
loop_until_stmt = "loop" "until" expr [ "max_iters" expr ] ":" block ;
for_stmt        = "for" pattern "in" expr ":" block ;
simple_stmt     = simple_line NEWLINE ;
simple_line     = assign_stmt | aug_assign_stmt | return_stmt | yield_stmt | emit_stmt
                | breakpoint_stmt | "pass" | "break" | "continue" | expr ;
assign_stmt     = "mut" IDENT [ ":" type ] "=" expr
                | assign_target [ ":" type ] "=" expr ;
assign_target   = IDENT | tuple_pattern | struct_pattern | enum_pattern
                | mutation_target ;
mutation_target = atom { call_suffix | "." IDENT | subscript_suffix }
                  ( "." IDENT | subscript_suffix ) ;
aug_assign_stmt = ( IDENT | mutation_target ) aug_op expr ;
                  (* desugars to `target = target op expr` (§3.8); not "mut",
                     not annotated, not a destructuring pattern *)
aug_op          = "+=" | "-=" | "*=" | "/=" | "//=" | "%=" ;
return_stmt     = "return" [ expr ] ;

effect_row      = "{" [ effect { "," effect } ] "}" ;
                  (* "*" is the all-effects wildcard (top); §3.6. An OMITTED row
                     is inferred/fail-closed, not a wildcard, and is required
                     explicitly at `assure silver`+. *)
effect          = "*"
                | ("model" | "fs" | "net" | "proc" | "code" | "memory" | "db"
                | "env" | "config" | "observe" | "event" | "policy" | "package"
                | "ui" | "human" | "agent") "." IDENT [ "(" [ expr_list ] ")" ]
                | "clock" | "random" | "ffi.call" ;
                  (* Scope arguments are positional (`fs.write("out/**")`); a
                     keyword argument is a parse error. *)

match_stmt      = "match" expr ":" NEWLINE INDENT { case_clause } DEDENT ;
case_clause     = "case" pattern [ "if" expr ] ":" block ;
pattern         = or_pattern ;
or_pattern      = base_pattern { "|" base_pattern } ;
base_pattern    = "_" | literal_pattern | regex_pattern | struct_pattern
                | enum_pattern | tuple_pattern | bind_pattern ;
literal_pattern = NUMBER | STRING | "true" | "false" | "None" ;     (* no QUANTITY patterns *)
struct_pattern  = qualified_name "(" [ IDENT "=" pattern
                  { "," IDENT "=" pattern } ] ")" ;
enum_pattern    = qualified_name [ "(" [ pattern { "," pattern } ] ")" ] ;
tuple_pattern   = "(" pattern { "," pattern } [ "," ] ")" ;
bind_pattern    = IDENT ;
regex_pattern   = "re" STRING ;
template_expr   = ( "f" | "rf" | "fr" | "sql" ) STRING ;   (* rf/fr = raw template, D126 *)
validate_expr   = "validate" expr ":" block ;
with_stmt       = "with" ( "policy" "(" expr ")"
                         | qualified_name "=" expr
                         | expr [ "as" IDENT ] ) ":" block ;
expect_stmt     = "expect" ( semantics_pred | IDENT "=" expr | expr ) ":" block
                  { "except" IDENT [ "as" IDENT ] ":" block } ;
comprehension   = "[" expr "for" pattern "in" expr [ "if" expr ] "]"
                | "{" expr ":" expr "for" pattern "in" expr [ "if" expr ] "}"
                | "{" expr "for" pattern "in" expr [ "if" expr ] "}" ;
list_comp       = "[" expr "for" pattern "in" expr [ "if" expr ] "]" ;

template_decl   = [ "pub"? ] "template" IDENT "(" [ params ] ")" "->" prompt_type
                  ":" template_block ;
template_block  = NEWLINE INDENT { template_item | contract_clause | statement } DEDENT ;
template_item   = "role" role_name ":" template_block | "text" text_expr NEWLINE
                | "use" "template" call_expr NEWLINE ;
text_expr       = STRING | "f" STRING ;
role_name       = "system" | "developer" | "user" | "assistant" | "tool" | "data"
                | IDENT ;
prompt_type     = "Prompt" "[" type "]" ;

context_decl    = [ "pub"? ] "context" IDENT ":" NEWLINE INDENT
                  { context_item } DEDENT ;
context_item    = "state" IDENT { "|" IDENT } NEWLINE       (* first state is initial *)
                | "slot" IDENT "=" expr NEWLINE
                | "transition" IDENT "->" IDENT "on" call_sig ":"
                  context_block
                | sem_decl | "sem"? STRING NEWLINE ;
context_block   = NEWLINE INDENT { "replace" "slot" IDENT "=" expr NEWLINE
                  | "ensure" expr NEWLINE | "check" expr NEWLINE } DEDENT ;
                  (* Transition endpoints must be declared by `state`. *)

sem_decl        = "sem"? qualified_name "=" STRING NEWLINE ;
model_decl      = [ "pub"? ] "model"? IDENT "=" "model" "(" args ")" NEWLINE ;

args_decl       = [ "pub"? ] "args" IDENT ":" NEWLINE INDENT { arg_item } DEDENT ;
arg_item        = IDENT ":" type "=" ( "option" | "flag" ) "(" args ")" NEWLINE ;

config_decl     = [ "pub"? ] "config" IDENT ":" NEWLINE INDENT
                  { config_item } DEDENT ;
config_item     = "source" config_source NEWLINE
                | config_field | contract_clause ;
config_field    = IDENT ":" ( config_leaf | config_block ) ;
config_leaf     = type [ "=" expr ] [ "sem" STRING ] [ "where" expr ] NEWLINE ;
config_block    = NEWLINE INDENT { config_item } DEDENT ;
config_source   = ( ( "yaml" | "json" | "toml" ) expr [ "optional" ]
                | "env" "prefix" STRING
                | "cli" expr ) [ "as" IDENT ] ;

container_decl  = [ "pub"? ] "container" IDENT ":" NEWLINE INDENT
                  { container_item } DEDENT ;
container_item  = "args" IDENT NEWLINE
                | "config" IDENT NEWLINE
                | "bind" type [ "named" STRING ] [ "=" expr ] [ "lifetime" "singleton" ] NEWLINE
                | sem_decl | "sem"? STRING NEWLINE ;
component_decl  = [ "pub"? ] "component" IDENT ":" NEWLINE INDENT
                  { component_item } DEDENT ;
component_item  = "lifetime" "singleton" NEWLINE
                | "inject" ":" NEWLINE INDENT { inject_field } DEDENT
                | sem_decl | "sem"? STRING NEWLINE | def ;
inject_field    = IDENT ":" type [ "named" STRING ] NEWLINE ;
provide_decl    = [ "pub"? ] "provide" IDENT "(" [ params ] ")" "->" type
                  [ "lifetime" "singleton" ] ":" block ;
                  (* `singleton` is the one implemented lifetime: the first
                     result is reused, different arguments raise
                     `SingletonConflict`. `transient`/`scoped(...)` are rejected. *)
inject_expr     = "inject" type [ "named" STRING ] ;

collector_decl  = [ "pub"? ] "collector" IDENT ":" NEWLINE INDENT
                  { collector_item } DEDENT ;
collector_item  = IDENT ":" type [ "=" expr ]
                  { "mode" collector_mode | "retention" retention } NEWLINE
                | "export" "local" NEWLINE ;
                  (* `mode` and `retention` each at most once, either order.
                     `export local` writes `.sema/collectors/<Name>.json` at
                     run end; it is the only sink. *)
collector_mode  = "series" | "set" | "bag" | "last" ;   (* default `series` *)
retention       = ( "ring" | "limit" ) "(" NUMBER ")" ;   (* positive int literal *)
tap_expr        = expr "|>" collector_sink ;
collector_sink  = qualified_name [ "(" [ args ] ")" ] ;

parallel_expr   = "parallel" [ "stream" ] postfix_expr parallel_op lambda_expr
                  [ parallel_opts ]
                | "parallel" postfix_expr "reduce" postfix_expr "with" lambda_expr
                  [ parallel_opts ]
                | "parallel" list_comp ;
parallel_op     = "map" | "filter" | "find" | "any" | "all" ;
parallel_opts   = [ parallel_merge ] [ "limit" expr ] [ "chunk" expr ]
                  [ "on_error" parallel_error ] ;
parallel_merge  = "ordered" | "unordered" | "stable" ;
parallel_error  = "fail_fast" | "collect" | "skip" ;
                  (* §5.17, D153: the reference executor runs `parallel`
                     sequentially in input order, so every merge mode,
                     `limit` and `chunk` hold by construction; only
                     `parallel [agent(x) for x in xs]` fans out, sized by
                     `[scheduler] max_agent_parallel`. `collect` applies to
                     `map` only, `skip` to `map`/`filter`. `by <profile>` and
                     `worker` declarations are rejected. *)

expr            = lambda_expr ;
lambda_expr     = conditional_expr
                | IDENT "=>" lambda_expr
                | "(" [ params ] ")" "=>" lambda_expr
                | "lambda" [ IDENT { "," IDENT } ] ":" lambda_expr ;
conditional_expr= tap_chain [ "if" tap_chain "else" conditional_expr ] ;
tap_chain       = iff_expr { "|>" postfix_expr } ;
iff_expr        = implication_expr { "⇔" implication_expr } ;
implication_expr= or_expr [ "⇒" implication_expr ] ;
or_expr         = and_expr { ( "or" | "xor" | "∨" | "⊕"
                              | "~" "or" | "~" "xor" ) and_expr } ;
and_expr        = not_expr { ( "and" | "∧" | "~" "and" ) not_expr } ;
not_expr        = [ "not" | "¬" | "~" "not" | "bitnot" ] not_expr
                | comparison_expr ;
comparison_expr = set_expr { comparison_tail } ;
comparison_tail = ( "==" | "!=" | "<" | "<=" | ">" | ">="
                  | "in" | "not" "in" | "∈" | "∉" | "⊆" | "⊂" | "⊇"
                  | "~<" | "~>" | "~<=" | "~>=" | "~!=" | "~" "in" ) set_expr
                | "~=" set_expr [ "with" kwargs ]
                | "is" [ "not" ] qualified_name ;
set_expr        = bit_or_expr { ( "∪" | "∩" | "∖" | "△" ) bit_or_expr } ;
bit_or_expr     = bit_xor_expr { "|" bit_xor_expr } ;
bit_xor_expr    = bit_and_expr { "^" bit_and_expr } ;
bit_and_expr    = shift_expr { "&" shift_expr } ;
shift_expr      = additive_expr { ( "<<" | ">>" ) additive_expr } ;
additive_expr   = multiplicative_expr
                  { ( "+" | "-" | "~+" | "~-" ) multiplicative_expr } ;
multiplicative_expr
                = power_expr { ( "*" | "/" | "//" | "%" ) power_expr } ;
power_expr      = unary_expr [ "**" power_expr ] ;
unary_expr      = [ "+" | "-" ] unary_expr | postfix_expr ;
postfix_expr    = atom { call_suffix | "." IDENT | subscript_suffix
                      | semantic_index_suffix | "?" } ;
call_expr       = postfix_expr ;
call_suffix     = "(" [ args ] ")" ;
subscript_suffix= "[" ( expr | [ expr ] ":" [ expr ] [ ":" [ expr ] ] ) "]" ;
semantic_index_suffix = "~" "[" expr "]" ;
atom            = literal | qualified_name | template_expr | list_expr
                | dict_or_set_expr | tuple_or_group | comprehension
                | parallel_expr | spawn_expr | validate_expr | semantics_pred
                | inject_expr ;
list_expr       = "[" [ list_elem { "," list_elem } [ "," ] ] "]" ;
list_elem       = "..." expr | expr ;
dict_or_set_expr= "{" [ ( expr ":" expr { "," expr ":" expr }
                         | list_elem { "," list_elem } ) [ "," ] ] "}" ;
tuple_or_group  = "(" [ expr { "," expr } [ "," ] ] ")" ;
semantics_pred  = "semantics" "(" STRING { "," expr } [ "," kwargs ] ")" ;
(* `~` is the semantic sigil: `xs ~[q]`, `a ~< b`, `a ~+ b`, `a ~in b`, `a ~and
   b`, `~not a`, etc. all derive `model.invoke`. Bitwise NOT is `bitnot` (since
   `~` is reserved for semantics); strict boolean xor is `xor`. Semantic
   primitives are the `semantic.<verb>(subject, query, ...)` namespace
   (filter/rank/map/extract/summarize/translate/choose/query/combine/correct/
   unique/similar/select). A type controls its semantic representation via the
   coercion protocol — methods `sem_text(self) -> str` and/or `embed(self) ->
   Embedding` (§5.30); pipelines attach via `with pipeline(pre=[..], post=[..])`. *)

policy_decl     = [ "pub"? ] "policy" IDENT ":" NEWLINE INDENT
                  { policy_rule } DEDENT ;
policy_attach   = "policy" "attach" IDENT NEWLINE ;     (* module-level attachment, §5.8 *)
policy_rule     = policy_single | policy_group | example_group
                | "justification" STRING NEWLINE ;      (* quoted in every denial *)
policy_single   = ( "allow" | "forbid" [ "cap" ] ) effect_list
                  [ "except" except_list ] NEWLINE ;
policy_group    = ( "allow" | "forbid" [ "cap" ] ) ":" NEWLINE INDENT
                  { effect_list [ "except" except_list ] NEWLINE } DEDENT ;
effect_list     = effect { "," effect } ;
except_list     = ( effect | STRING ) { "," ( effect | STRING ) } ;
example_group   = "examples" ":" NEWLINE INDENT { example_case } DEDENT ;
example_case    = ( "allow" | "deny" ) ":" NEWLINE INDENT { expr NEWLINE } DEDENT ;
                  (* A denial rule is `forbid`; `deny:` exists only as the
                     denied-example group inside `examples:`. Policy `deny`
                     rules, `where` predicates and `budget` rules are
                     rejected: the governor decides on the effect path and
                     its scope only. *)

monitor_decl    = [ "pub"? ] "monitor"? IDENT "on" qualified_name ":"
                  NEWLINE INDENT { monitor_item } DEDENT ;
monitor_item    = "capture" expr_list NEWLINE
                | "test" "conformal_martingale" "(" [ "alpha" "=" NUMBER ] ")" NEWLINE
                | "on" ( "drifted" | "undecided" ) ":" block
                | "sem"? STRING NEWLINE ;
                  (* `capture` names the scored channels (required when the
                     target returns a struct; a bare result-field name
                     abbreviates `result.<name>`). `alpha` is a float literal
                     in (0, 0.5], default 0.01. *)

supervise       = "supervise"? [ IDENT ] ":" NEWLINE INDENT
                  { supervise_item } DEDENT ;
supervise_item  = "restart" restart_kw { "," restart_kw } NEWLINE
                | "fallback" expr NEWLINE
                | "heal" [ heal_kw { "," heal_kw } ] ":" heal_block
                | statement ;
                  (* `restart`/`fallback`/`heal` are read only as direct lines
                     of the `supervise:` block; kwargs on the `supervise`
                     line itself are rejected. *)
restart_kw      = ( "limit" | "window" ) "=" expr ;
heal_kw         = ( "attempts" | "window" ) "=" expr ;
                  (* `limit`/`attempts` count admissions inside a sliding
                     `window` (a duration such as `60s` or `1h`), both
                     enforced (§5.11). *)
heal_block      = NEWLINE INDENT { "require" expr NEWLINE
                  | "rollout" IDENT { "->" IDENT } NEWLINE } DEDENT ;

event_decl      = [ "pub"? ] "event"? IDENT ":" NEWLINE INDENT
                  { field_decl | sem_decl | "sem"? STRING NEWLINE } DEDENT ;
emit_stmt       = "emit" qualified_name "(" [ args ] ")" ;
                  (* checked against the declared fields: unknown or missing
                     fields are TypeErrors, defaults fill omitted fields, a
                     field `where` refinement is checked at the emit. *)
subscriber_decl = [ "pub"? ] "subscriber"? IDENT "on" qualified_name ":"
                  NEWLINE INDENT
                  [ "sem"? STRING NEWLINE ]
                  "handle" [ IDENT ] [ "!" effect_row ] ":" block DEDENT ;
                  (* Exactly one `handle`. A row confines the handler like a
                     function row; without one it runs under the emitter's
                     frame. Delivery is synchronous at the `emit`. *)

ported_def      = "ported"? "def" IDENT "(" [ params ] ")" [ "->" type ]
                  "from" STRING ":" ported_block ;
ported_block    = NEWLINE INDENT { contract_clause } DEDENT ;
ported_import   = "ported"? "import" STRING "as" IDENT NEWLINE ;
native_import   = "native"? "import" ( qualified_name | STRING ) [ "as" IDENT ] NEWLINE ;
bridge_decl     = [ "pub"? ] "bridge" bridge_mode IDENT [ "from" STRING ] ":"
                  NEWLINE
                  INDENT { bridge_expose | foreign_block | bridge_meta } DEDENT ;
bridge_mode     = "python.inline" | "python.isolated" | "js.component"
                | "js.host" | "node.host" | "c.abi" | "cpp.abi" ;
bridge_expose   = "expose" def
                | "expose" ":" NEWLINE INDENT { def } DEDENT ;
foreign_block   = "begin" IDENT NEWLINE FOREIGN_TEXT "end" IDENT NEWLINE ;
bridge_meta     = ( "deps" STRING { [ "," ] STRING } | "link" STRING kwargs
                | "checksum" STRING | "symbol" STRING
                | "timeout" QUANTITY ) NEWLINE ;
                  (* One `deps` line may pin several requirements and the
                     separating commas are optional. `timeout` is the
                     per-request ceiling: at most one per bridge, a duration
                     literal within 1ms..=300s (`timeout 5s`). *)

scope_block     = "scope" ":" block ;
spawn_expr      = "spawn" call_expr ;
protocol_decl   = [ "pub"? ] "protocol"? IDENT ":" NEWLINE INDENT
                  { proto_transition } DEDENT ;
proto_transition= IDENT ":" type "->" IDENT { "|" IDENT } NEWLINE ;

assure_decl     = "assure"? ( "bronze" | "silver" | "gold" ) NEWLINE ;
test_decl       = "test"? STRING ":" block ;            (* verification entry point, §5.7 *)
service_decl    = [ "pub"? ] "service"? IDENT "at" expr ":" NEWLINE INDENT
                  { def_sig | sem_decl | "sem"? STRING NEWLINE
                  | "budget" service_kw { "," service_kw } NEWLINE } DEDENT ;
service_kw      = "time" "=" expr                       (* a duration, 1ms..=60s *)
                | "retries" "=" NUMBER ;                (* 0..=5 *)
yield_stmt      = "yield" expr ;                        (* stream def bodies only, §5.25 *)
breakpoint_stmt = "breakpoint" [ "when" ( semantics_pred | expr ) ] ;  (* §5.26 *)
equation_decl   = [ "pub"? ] "equation" IDENT "(" [ params ] ")" [ "->" type ]
                  ":" eq_block ;
equation_stmt   = "equation" ":" eq_block ;             (* bindings flow outward, §5.28 *)
theorem_decl    = "theorem" IDENT "(" [ params ] ")" ":" eq_block ;
                  (* §5.28/D109. No "->" type: a theorem states a proposition
                     rather than computing a value. Declaration position only —
                     there is no inline `theorem:` form. *)
eq_block        = NEWLINE INDENT { eq_item } DEDENT ;
eq_item         = IDENT [ "(" [ params ] ")" ] ":=" math_expr NEWLINE
                | "return" math_expr NEWLINE
                | math_expr NEWLINE ;
(* math_expr is the §5.28 notation: quantifiers ∀/∃/∃! with `x ∈ D :` binders,
   big operators Σ Π ⋃ ⋂ ∫ with _{binder} and ^{bound}, ∇/∂/d-dx/∇²/Δ,
   min/max/argmin/argmax/sup/inf with binder subscripts and `s.t.` constraint
   lists, ‖·‖_p, ⟨·,·⟩, |·|, set builder { x ∈ D : P }, ∪ ∩ ∖ △ ∈ ∉ ⊆ ⊂ ⊇, ¬ ∧ ∨ ⊕ ⇒ ⇔,
   `^` as power, postfix `!` and `^T`, `:=` definitions, ranges a..b. ASCII
   spellings (forall, exists, sum, prod, integral, grad, norm, inner, ...) are
   token-equivalent. Machine-readable sub-grammar: grammar/math.ebnf. *)

(* Neurosymbolic finite-domain constraint search (§5.51). `solve`, `var` and
   `constraint` are ordinary statement directives, so the domain and the
   constraint are plain Sema expressions; the block is legal anywhere a
   statement is. *)
solve_stmt      = "solve" [ "all" ] ":" NEWLINE INDENT { solve_item } DEDENT ;
solve_item      = "var" IDENT "in" expr NEWLINE
                | "constraint" expr NEWLINE ;

(* String literals (§5.13, D126). Prefixes bind lowercase and immediately
   adjacent to the quote; either quote character works everywhere:
     STRING       = [ prefix ] ( quoted | triple ) ;
     prefix       = "f" | "rf" | "fr" | "r" | "sql" | "re" ;
     quoted       = '"' { escape | CHAR } '"' | "'" { escape | CHAR } "'" ;
     triple       = '"""' RAW '"""' | "'''" RAW "'''" ;   (* raw, multi-line *)
     escape       = "\" ( "n" | "t" | "r" | "\" | '"' | "'" | "0" | "a" | "b"
                  | "f" | "v" | "{" | "}"
                  | "x" HEX HEX | "u" HEX HEX HEX HEX
                  | "U" HEX HEX HEX HEX HEX HEX HEX HEX
                  | NEWLINE ) ;                            (* non-raw bodies only *)
   Raw bodies (r/rf/fr/re) keep every backslash; `\<quote>` keeps both
   characters and does not terminate. Unknown escapes are lex errors.
   f/rf/fr/sql bodies carry `{expr[:format]}` interpolation holes with
   `{{`/`}}` literal braces (non-raw f also accepts `\{`/`\}`). *)

(* Shared syntactic and lexical productions. *)
decorator       = "@" qualified_name [ "(" [ args ] ")" ] NEWLINE ;
def_sig         = { decorator } [ "pub" ] [ "stream" ] [ "mut" ]
                  "def" IDENT [ type_params ] "(" [ params ] ")"
                  [ "->" type ] [ "!" effect_row ] NEWLINE ;
args            = argument { "," argument } [ "," ] ;
argument        = "..." expr | IDENT "=" expr | expr ;
kwargs          = IDENT "=" expr { "," IDENT "=" expr } [ "," ] ;
expr_list       = expr { "," expr } [ "," ] ;
call_sig        = qualified_name "(" [ params ] ")" ;

type            = union_type ;
union_type      = primary_type { "|" primary_type } ;
primary_type    = "Quantity" "[" unit_expr "]"              (* §5.55: dimension *)
                | qualified_name [ "[" type { "," type } "]" ]
                | "(" [ type { "," type } [ "," ] ] ")"
                | "(" [ type { "," type } ] ")" "->" type [ "!" effect_row ]
                | "None" ;
qualified_name  = IDENT { "." IDENT } ;
literal         = NUMBER | QUANTITY | STRING | "true" | "false" | "None" ;

(* Quantity literals (§5.55, D149, D154). A numeric literal immediately
   followed by a unit is ONE lexer token; `2.5nm` denotes Quantity(2.5, "nm").
     QUANTITY     = NUMBER unit_symbol [ "^" [ "-" | "+" ] DIGITS ] ;
                                    (* no spaces: `310K`, `5mM`, `2m^2`, `1s^-1` *)
     unit_symbol  = UNIT | PREFIX UNIT ;   (* exact symbol first, then one SI
                                              prefix + prefixable unit *)
   UNIT/PREFIX are the fixed tables of `sema_syntax::units`; any other
   identifier glued to a number (`5x`) is a lex error. *)
unit_expr       = unit_factor { ( "*" | "/" ) unit_factor } ;   (* left-assoc *)
unit_factor     = ( IDENT | "1" | "(" unit_expr ")" ) [ "^" [ "-" ] INT ] ;
                  (* the same grammar as unit strings `Quantity(x, "m^2/s")`,
                     which also accept `·` and juxtaposition for products *)

(* Interpolated token bodies are lexer-delimited; the parser recursively parses
   each expression and preserves the optional format suffix verbatim. *)
interpolation   = "{" expr [ ":" format_spec ] "}" ;
format_spec     = { FORMAT_CHAR } ;

(* INDENT/DEDENT are emitted from leading spaces after NEWLINE. Blank and
   comment-only lines do not affect indentation. IDENT, NUMBER, QUANTITY,
   STRING, FORMAT_CHAR, CHAR, RAW, and HEX are lexer tokens; `#` starts a line
   comment. *)
```

The normative grammar is a PEG; the published machine-readable CFG/GBNF export
**overapproximates** it, so grammar-constrained decoding raises the syntactic-validity rate
of *generated* Sema but the reference parser's post-check remains the decider — masks alone
are not the guarantee (THEORY.md T2; [05 §1.3](https://github.com/Xpitfire/sema/blob/main/docs/research/05-pl-theory-guarantees.md);
[grammar prompting, NeurIPS 2023](https://arxiv.org/abs/2305.19234)).

---
