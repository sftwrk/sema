/**
 * Tree-sitter grammar for the Sema programming language.
 *
 * Modeled on docs/LANGUAGE.md §6 "Core grammar sketch (EBNF)" and validated
 * against the example corpus under examples/<project>/src/*.sema.
 *
 * Indentation (INDENT/DEDENT/NEWLINE), string scanning (plain / f / rf / fr /
 * r / re / sql prefixes over "…" or '…' plus triple-quoted, with {expr}
 * interpolation) and `begin <lang> ... end <lang>` foreign blocks are handled
 * by the external scanner in src/scanner.c.
 */

const PREC = {
  lambda: -3,
  conditional: -2,
  pipeline: 1,
  sim: 2,
  iff: 2,
  implies: 3,
  or: 4,
  and: 5,
  not: 6,
  compare: 7,
  set: 8,
  plus: 10,
  times: 11,
  unary: 12,
  power: 13,
  postfix: 16,
};

// Soft keywords are ordinary identifiers everywhere their declaration head
// does not follow (LANGUAGE §5.18: "`pub` (a soft keyword, like all post-1.0
// additions)"), so each stays usable as an assignment target. `word:
// $.identifier` is not enough on its own: at statement start the declaration
// head is also valid, so the lexer prefers the keyword token and the
// assignment parse dies. Aliasing each one back to `identifier` in target
// position is the tree-sitter idiom for that (the grammar already did it for
// `native`/`ported`).
const SOFT_KEYWORD_TARGETS = [
  'agent', 'args', 'assure', 'bridge', 'budget', 'circuit', 'collector',
  'component', 'config', 'container', 'context', 'equation', 'event', 'law',
  'model', 'monitor', 'native', 'operator', 'policy', 'ported', 'protocol',
  'provide', 'scope', 'service', 'simulate', 'solve', 'stream', 'subscriber',
  'supervise', 'template', 'test', 'theorem', 'validate', 'worker',
];

module.exports = grammar({
  name: 'sema',

  externals: $ => [
    $._newline,
    $._indent,
    $._dedent,
    $.string_start,
    $._string_content,
    $.string_end,
    $.foreign_text,
    $._error_sentinel,
  ],

  extras: $ => [
    $.comment,
    /\s/,
    /\\\r?\n/,
  ],

  word: $ => $.identifier,

  conflicts: $ => [
    [$.primary_expression, $.lambda_parameter],
    [$.except_effects],
    [$._target, $.validate_assignment],
    [$.primary_expression, $.dotted_name],
    [$._case_pattern_atom, $.primary_expression],
    [$._case_pattern_atom, $.lambda_parameter, $.primary_expression],
    [$.qualified_pattern, $.primary_expression, $.dotted_name],
    // A soft keyword in target position is ambiguous with its own declaration
    // head for exactly the heads that can be followed by `:` with no name.
    [$._target, $.equation_definition],
    [$._target, $.scope_statement],
    [$._target, $.solve_statement],
  ],

  supertypes: $ => [
    $.expression,
    $.primary_expression,
  ],

  rules: {
    module: $ => repeat($._statement),

    // ------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------

    _statement: $ => choice(
      $._simple_statements,
      $._compound_statement,
    ),

    _simple_statements: $ => seq(
      sep1($._simple_statement, ';'),
      optional(';'),
      $._newline,
    ),

    _simple_statement: $ => choice(
      $.import_from_statement,
      $.import_statement,
      $.native_import,
      $.ported_import,
      $.assure_statement,
      $.model_declaration,
      $.sem_assignment,
      $.sem_clause,
      $.require_clause,
      $.ensure_clause,
      $.invariant_clause,
      $.check_clause,
      $.budget_clause,
      $.repair_clause,
      $.use_clause,
      $.symbol_clause,
      $.differential_clause,
      $.policy_attach,
      $.emit_statement,
      $.return_statement,
      $.yield_statement,
      $.breakpoint_statement,
      $.pass_statement,
      $.break_statement,
      $.continue_statement,
      $.mut_statement,
      $.expression_statement,
    ),

    _compound_statement: $ => choice(
      $.if_statement,
      $.while_statement,
      $.loop_until_statement,
      $.for_statement,
      $.match_statement,
      $.with_statement,
      $.expect_statement,
      $.scope_statement,
      $.supervise_statement,
      $.solve_statement,
      $.decorated_definition,
      $.function_definition,
      $.agent_definition,
      $.circuit_definition,
      $.operator_definition,
      $.ported_function,
      $.struct_definition,
      $.enum_definition,
      $.trait_definition,
      $.impl_definition,
      $.policy_definition,
      $.template_definition,
      $.context_definition,
      $.event_definition,
      $.subscriber_definition,
      $.monitor_definition,
      $.protocol_definition,
      $.collector_definition,
      $.worker_definition,
      $.args_definition,
      $.config_definition,
      $.component_definition,
      $.provide_definition,
      $.container_definition,
      $.bridge_definition,
      $.service_definition,
      $.test_definition,
      $.equation_definition,
      $.theorem_definition,
      $.validate_assignment,
    ),

    // --- simple statements ---

    import_statement: $ => seq(
      optional('pub'),
      'import',
      field('name', $.dotted_name),
      optional(seq('as', field('alias', $.identifier))),
      $._newline,
    ),

    import_from_statement: $ => seq(
      optional('pub'),
      'from',
      field('module', $.dotted_name),
      'import',
      commaSep1($.import_item),
      $._newline,
    ),

    import_item: $ => seq(
      field('name', $.identifier),
      optional(seq('as', field('alias', $.identifier))),
    ),

    native_import: $ => seq(
      'native',
      'import',
      field('name', choice($.dotted_name, $.string)),
      optional(seq('as', field('alias', $.identifier))),
      $._newline,
    ),

    ported_import: $ => seq(
      'ported',
      'import',
      field('source', $.string),
      'as',
      field('alias', $.identifier),
      $._newline,
    ),

    assure_statement: $ => seq(
      'assure',
      field('level', choice('bronze', 'silver', 'gold')),
      $._newline,
    ),

    model_declaration: $ => seq(
      optional('pub'),
      'model',
      field('name', $.identifier),
      '=',
      field('value', $.expression),
      $._newline,
    ),

    sem_assignment: $ => seq(
      'sem',
      field('target', $.dotted_name),
      '=',
      field('description', $.string),
      $._newline,
    ),

    sem_clause: $ => seq('sem', $.string, $._newline),
    require_clause: $ => seq('require', $.expression, $._newline),
    ensure_clause: $ => seq('ensure', $.expression, $._newline),
    invariant_clause: $ => seq('invariant', $.expression, $._newline),
    check_clause: $ => seq('check', $.expression, $._newline),
    budget_clause: $ => seq('budget', commaSep1($.keyword_argument), $._newline),
    repair_clause: $ => seq('repair', commaSep1($.keyword_argument), $._newline),
    symbol_clause: $ => seq('symbol', $.string, $._newline),

    differential_clause: $ => seq(
      'differential', 'against', $.identifier, $._newline,
    ),

    use_clause: $ => seq(
      'use',
      choice(
        seq('template', $.expression),
        seq('context', $.expression),
        seq('protocol', $.dotted_name),
        seq('tools', $.list),
      ),
      $._newline,
    ),

    policy_attach: $ => seq('policy', 'attach', $.identifier, $._newline),

    emit_statement: $ => seq('emit', $.expression, $._newline),

    return_statement: $ => seq('return', optional($.expression), $._newline),
    yield_statement: $ => seq('yield', $.expression, $._newline),

    breakpoint_statement: $ => seq(
      'breakpoint',
      optional(seq('when', $.expression)),
      $._newline,
    ),

    pass_statement: $ => seq('pass', $._newline),
    break_statement: $ => seq('break', $._newline),
    continue_statement: $ => seq('continue', $._newline),

    mut_statement: $ => seq(
      'mut',
      field('name', $.identifier),
      optional(seq(':', field('type', $.type))),
      '=',
      field('value', $.expression),
      $._newline,
    ),

    expression_statement: $ => choice(
      seq($.expression, $._newline),
      seq($.assignment, $._newline),
    ),

    assignment: $ => seq(
      field('left', $._left_hand_side),
      choice(
        seq('=', field('right', $.expression)),
        seq(':', field('type', $.type), '=', field('right', $.expression)),
      ),
    ),

    _left_hand_side: $ => choice(
      $._target,
      $.target_list,
      $.tuple_pattern,
      $.constructor_assignment_pattern,
    ),
    target_list: $ => prec(-1, seq($.case_pattern, repeat1(seq(',', $.case_pattern)))),
    // No `prec` here: a statement-initial `a.b(c)` is ambiguous between this
    // destructuring target and an ordinary call expression, and a precedence
    // would resolve that ambiguity in the table (killing the call parse)
    // instead of leaving it to the declared conflict below.
    constructor_assignment_pattern: $ => seq(
      field('name', $.dotted_name),
      $.case_pattern_arguments,
    ),
    _target: $ => choice(
      $.identifier,
      ...SOFT_KEYWORD_TARGETS.map((kw) => alias(kw, $.identifier)),
      $.attribute,
      $.subscript,
    ),

    // --- compound statements ---

    if_statement: $ => seq(
      'if',
      field('condition', $.expression),
      ':',
      field('consequence', $.block),
      repeat(field('alternative', $.elif_clause)),
      optional(field('alternative', $.else_clause)),
    ),

    elif_clause: $ => seq(
      'elif',
      field('condition', $.expression),
      ':',
      field('consequence', $.block),
    ),

    else_clause: $ => seq('else', ':', field('body', $.block)),

    while_statement: $ => seq(
      'while',
      field('condition', $.expression),
      ':',
      field('body', $.block),
    ),

    loop_until_statement: $ => seq(
      'loop',
      'until',
      field('condition', $._loop_until_condition),
      optional(seq('max_iters', field('max_iters', $.expression))),
      ':',
      field('body', $.block),
    ),

    _loop_until_condition: $ => choice(
      $.comparison_operator,
      $.boolean_operator,
      $.not_operator,
      $.primary_expression,
    ),

    for_statement: $ => seq(
      'for',
      field('left', $._for_targets),
      'in',
      field('right', $.expression),
      ':',
      field('body', $.block),
    ),

    _for_targets: $ => sep1($.case_pattern, ','),

    match_statement: $ => seq(
      'match',
      field('subject', $.expression),
      ':',
      $._newline,
      $._indent,
      repeat1($.case_clause),
      $._dedent,
    ),

    case_clause: $ => seq(
      'case',
      field('pattern', $.case_pattern),
      optional(seq('if', field('guard', $.expression))),
      ':',
      field('consequence', $.block),
    ),

    case_pattern: $ => sep1($._case_pattern_atom, '|'),

    _case_pattern_atom: $ => choice(
      alias('_', $.wildcard_pattern),
      $.string,
      $.number,
      $.true,
      $.false,
      $.none,
      $.tuple_pattern,
      alias($.identifier, $.bind_pattern),
      $.qualified_pattern,
      $.class_pattern,
    ),

    tuple_pattern: $ => seq(
      '(',
      commaSep1($.case_pattern),
      optional(','),
      ')',
    ),

    class_pattern: $ => prec(1, seq(
      field('name', $.dotted_name),
      $.case_pattern_arguments,
    )),
    // `prec` is deliberately absent (see `constructor_assignment_pattern`): at
    // statement start `a.b` is also an ordinary attribute expression, and the
    // declared `[$._case_pattern_atom, $.primary_expression]` conflict is what
    // must decide, not a table-level precedence.
    qualified_pattern: $ => seq(
      $.identifier,
      repeat1(seq('.', $.identifier)),
    ),

    case_pattern_arguments: $ => seq(
      '(',
      commaSep(choice(
        $.case_pattern,
        seq(field('name', $.identifier), '=', $.case_pattern),
      )),
      optional(','),
      ')',
    ),

    with_statement: $ => seq(
      'with',
      choice(
        seq('policy', '(', $.expression, ')'),
        seq($.expression, optional(seq('as', $.identifier))),
      ),
      ':',
      field('body', $.block),
    ),

    expect_statement: $ => seq(
      'expect',
      choice($.expect_binding, field('condition', $.expression)),
      ':',
      field('body', $.block),
      repeat($.except_clause),
    ),

    expect_binding: $ => seq(
      field('name', $.identifier),
      '=',
      field('value', $.expression),
    ),

    except_clause: $ => seq(
      'except',
      field('error', $.identifier),
      optional(seq('as', field('alias', $.identifier))),
      ':',
      field('body', $.block),
    ),

    scope_statement: $ => seq('scope', ':', field('body', $.block)),

    // Clauses mirror the runtime (calls.rs exec_supervise) and LANGUAGE §6:
    // restart/fallback/heal only. `lane` belongs to worker profiles and
    // `enter` is defined nowhere — both were removed from this rule (D128);
    // inside a supervise body they parse as generic (inert) directives that
    // `sema check` now flags.
    supervise_statement: $ => seq(
      optional('pub'),
      'supervise',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.restart_clause,
        $.fallback_clause,
        $.heal_clause,
        $._statement,
      )),
      $._dedent,
    ),

    restart_clause: $ => seq('restart', commaSep1($.keyword_argument), $._newline),
    fallback_clause: $ => seq('fallback', $.expression, $._newline),

    heal_clause: $ => seq(
      'heal',
      commaSep1($.keyword_argument),
      ':',
      $._newline,
      $._indent,
      repeat1(choice($.rollout_clause, $._statement)),
      $._dedent,
    ),

    rollout_clause: $ => seq(
      'rollout',
      $.identifier,
      repeat1(seq('->', $.identifier)),
      $._newline,
    ),

    // Neurosymbolic constraint solving (§5.51): `solve:` / `solve all:` with
    // `var <name> in <domain>` and `constraint <expr>` lines.
    solve_statement: $ => seq(
      'solve',
      optional(field('mode', 'all')),
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.var_clause,
        $.constraint_clause,
        $._statement,
      )),
      $._dedent,
    ),

    var_clause: $ => seq(
      'var',
      field('name', $.identifier),
      'in',
      field('domain', $.expression),
      $._newline,
    ),

    constraint_clause: $ => seq(
      'constraint',
      field('condition', $.expression),
      $._newline,
    ),

    // --- definitions ---

    decorated_definition: $ => seq(
      repeat1($.decorator),
      field('definition', choice(
        $.function_definition,
        $.agent_definition,
        $.circuit_definition,
        $.operator_definition,
        $.ported_function,
        $.struct_definition,
        $.enum_definition,
      )),
    ),

    decorator: $ => seq(
      '@',
      field('name', $.dotted_name),
      optional($.argument_list),
      $._newline,
    ),

    function_definition: $ => seq(
      optional(alias('pub', $.modifier)),
      optional(alias('simulate', $.modifier)),
      optional(alias('stream', $.modifier)),
      optional(alias('mut', $.modifier)),
      'def',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $.type))),
      optional(field('effects', $.effect_row)),
      optional($.by_clause),
      ':',
      field('body', $.block),
    ),

    agent_definition: $ => seq(
      optional(alias('pub', $.modifier)),
      'agent',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $.type))),
      optional(field('effects', $.effect_row)),
      optional($.by_clause),
      ':',
      field('body', $.block),
    ),

    circuit_definition: $ => seq(
      optional(alias('pub', $.modifier)),
      'circuit',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $.type))),
      optional(field('effects', $.effect_row)),
      ':',
      field('body', $.block),
    ),

    // Generic type parameters §5.29 — erased at runtime, e.g. `def f[T, U: Ord]`.
    // Each parameter may carry `+`-joined trait bounds (§3.9).
    type_parameters: $ => seq('[', commaSep1($.type_parameter), optional(','), ']'),
    type_parameter: $ => seq(
      field('name', $.identifier),
      optional(seq(':', field('bound', $.identifier), repeat(seq('+', field('bound', $.identifier))))),
    ),

    by_clause: $ => seq('by', $.expression),

    operator_definition: $ => seq(
      optional(alias('simulate', $.modifier)),
      'operator',
      field('name', choice($.operator_token, $.infix_head)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $.type))),
      optional(field('effects', $.effect_row)),
      optional($.by_clause),
      ':',
      field('body', $.block),
    ),

    operator_token: _ => choice(
      '+', '-', '*', '/', '%', '&', '|', '^', '<<', '>>', '==', '~=',
    ),

    infix_head: $ => seq(
      'infix',
      $.string,
      'precedence',
      choice('additive', 'multiplicative', 'comparison', 'logical'),
    ),

    ported_function: $ => seq(
      'ported',
      'def',
      field('name', $.identifier),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $.type))),
      'from',
      field('source', $.string),
      ':',
      field('body', $.block),
    ),

    parameters: $ => seq('(', commaSep($.parameter), optional(','), ')'),

    parameter: $ => seq(
      optional(field('splat', choice('*', '**'))),   // *args / **kwargs §5.29
      field('name', $.identifier),
      optional(seq(':', field('type', $.type))),
      optional(seq('=', field('default', $.expression))),
    ),

    effect_row: $ => seq('!', '{', commaSep($.effect), optional(','), '}'),

    // `*` is the all-effects wildcard (§3.6); an omitted row is inferred, not `*`.
    effect: $ => choice(
      '*',
      seq(
        field('name', $.dotted_name),
        optional($.argument_list),
      ),
    ),

    struct_definition: $ => seq(
      optional('pub'),
      'struct',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      optional(seq('(', commaSep1($.identifier), ')')),
      ':',
      $._newline,
      $._indent,
      repeat1($._struct_item),
      $._dedent,
    ),

    _struct_item: $ => choice(
      $.docstring,
      $.field_definition,
      $.sem_clause,
      $.require_clause,
      $.ensure_clause,
      $.invariant_clause,
      $.check_clause,
      $.function_definition,
      $.decorated_definition,
    ),

    // A leading `"""..."""` describing the enclosing declaration (§5.47). A no-op
    // at runtime; reflected by `sema doc`.
    docstring: $ => seq($.string, $._newline),

    field_definition: $ => seq(
      field('name', $.identifier),
      ':',
      field('type', $.type),
      optional(seq('sem', field('sem', $.string))),
      optional(seq('where', field('where', $.expression))),
      optional(seq('coerce', 'by', field('coerce', $.dotted_name))),
      $._newline,
    ),

    enum_definition: $ => seq(
      optional('pub'),
      'enum',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      optional(seq('(', commaSep1($.identifier), ')')),
      ':',
      $._newline,
      $._indent,
      repeat1(choice($.docstring, $.variant_line, $.sem_clause, $.function_definition)),
      $._dedent,
    ),

    variant_line: $ => seq(
      $.enum_variant,
      repeat(seq('|', $.enum_variant)),
      $._newline,
    ),

    enum_variant: $ => seq(
      field('name', $.identifier),
      optional($.parameters),
    ),

    impl_definition: $ => seq(
      'impl',
      field('trait', $.identifier),
      'for',
      field('type', $.type),
      ':',
      $._newline,
      $._indent,
      repeat1($.function_definition),
      $._dedent,
    ),

    // `trait Name [(Super1, Super2)]:` — supertraits, required method signatures,
    // default (provided) methods, and `law` contracts (§3.9).
    trait_definition: $ => seq(
      optional('pub'),
      'trait',
      field('name', $.identifier),
      optional(seq('(', commaSep1($.identifier), ')')),
      ':',
      $._newline,
      $._indent,
      repeat1($._trait_item),
      $._dedent,
    ),

    _trait_item: $ => choice(
      $.docstring,
      $.function_signature,
      $.function_definition,
      $.law_clause,
      $.sem_clause,
    ),

    // A required trait method: a `def` header with no body block.
    function_signature: $ => seq(
      'def',
      field('name', $.identifier),
      optional(field('type_parameters', $.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $.type))),
      optional(field('effects', $.effect_row)),
      $._newline,
    ),

    law_clause: $ => seq(
      'law',
      field('name', $.identifier),
      ':',
      field('body', $.expression),
      $._newline,
    ),

    // --- policy ---

    policy_definition: $ => seq(
      optional('pub'),
      'policy',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1($._policy_item),
      $._dedent,
    ),

    _policy_item: $ => choice(
      $.allow_rule,
      $.forbid_rule,
      $.examples_block,
      $.example_rule,
      $.policy_budget,
      $.justification_clause,
    ),

    allow_rule: $ => seq(
      'allow',
      choice(
        seq(':', $._newline, $._indent, repeat1($.effect_line), $._dedent),
        seq($.effect_line),
      ),
    ),

    forbid_rule: $ => seq(
      'forbid',
      optional('cap'),
      choice(
        seq(':', $._newline, $._indent, repeat1($.effect_line), $._dedent),
        seq($.effect_line),
      ),
    ),

    effect_line: $ => seq(commaSep1($.policy_effect), $._newline),

    policy_effect: $ => seq(
      field('name', $.dotted_name),
      optional($.argument_list),
      optional($.except_effects),
      optional(seq('where', $.expression)),
    ),

    except_effects: $ => seq(
      'except',
      commaSep1(choice(
        $.string,
        seq($.dotted_name, optional($.argument_list)),
      )),
    ),

    examples_block: $ => seq(
      'examples',
      ':',
      $._newline,
      $._indent,
      repeat1($.example_case),
      $._dedent,
    ),

    example_case: $ => seq(
      field('verdict', choice('allow', 'deny')),
      ':',
      $._newline,
      $._indent,
      repeat1(seq($.expression, $._newline)),
      $._dedent,
    ),

    example_rule: $ => seq(
      'example',
      field('verdict', choice('allow', 'deny')),
      ':',
      $.expression,
      $._newline,
    ),

    policy_budget: $ => seq(
      'budget',
      $.identifier,
      choice('<=', '<', '=='),
      $.expression,
      $._newline,
    ),

    justification_clause: $ => seq('justification', $.string, $._newline),

    // --- template ---

    template_definition: $ => seq(
      optional('pub'),
      'template',
      field('name', $.identifier),
      field('parameters', $.parameters),
      '->',
      field('return_type', $.type),
      ':',
      $._template_suite,
    ),

    _template_suite: $ => seq(
      $._newline,
      $._indent,
      repeat1($._template_item),
      $._dedent,
    ),

    _template_item: $ => choice(
      $.role_block,
      $.text_statement,
      $.template_for_statement,
      $.template_match_statement,
      $.template_if_statement,
      $._simple_statements,
    ),

    role_block: $ => seq(
      'role',
      field('name', $.identifier),
      ':',
      $._template_suite,
    ),

    text_statement: $ => seq('text', $.expression, $._newline),

    template_for_statement: $ => seq(
      'for',
      field('left', $._for_targets),
      'in',
      field('right', $.expression),
      ':',
      $._template_suite,
    ),

    template_match_statement: $ => seq(
      'match',
      field('subject', $.expression),
      ':',
      $._newline,
      $._indent,
      repeat1($.template_case_clause),
      $._dedent,
    ),

    template_case_clause: $ => seq(
      'case',
      field('pattern', $.case_pattern),
      optional(seq('if', field('guard', $.expression))),
      ':',
      $._template_suite,
    ),

    template_if_statement: $ => seq(
      'if',
      field('condition', $.expression),
      ':',
      $._template_suite,
      optional(seq('else', ':', $._template_suite)),
    ),

    // --- context ---

    context_definition: $ => seq(
      optional('pub'),
      'context',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1($._context_item),
      $._dedent,
    ),

    _context_item: $ => choice(
      $.context_model,
      $.context_state,
      $.context_slot,
      $.context_transition,
      $.sem_clause,
    ),

    context_model: $ => seq('model', $.expression, $._newline),

    context_state: $ => seq(
      'state',
      $.identifier,
      repeat(seq('|', $.identifier)),
      $._newline,
    ),

    context_slot: $ => seq(
      'slot',
      field('name', $.identifier),
      'role',
      field('role', $.identifier),
      optional(seq('retention', $.expression)),
      optional(seq('budget', commaSep1($.keyword_argument))),
      '=',
      field('value', $.expression),
      $._newline,
    ),

    context_transition: $ => seq(
      'transition',
      field('from', $.identifier),
      '->',
      field('to', $.identifier),
      'on',
      field('trigger', $.identifier),
      field('parameters', $.parameters),
      ':',
      $._newline,
      $._indent,
      repeat1(choice($.context_action, $._statement)),
      $._dedent,
    ),

    context_action: $ => seq(
      choice('replace', 'append', 'drop'),
      'slot',
      field('name', $.identifier),
      optional(seq('role', field('role', $.identifier))),
      optional(seq('=', field('value', $.expression))),
      $._newline,
    ),

    // --- event / subscriber / monitor ---

    event_definition: $ => seq(
      optional('pub'),
      'event',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.field_definition,
        $.sem_clause,
        $.invariant_clause,
        $.check_clause,
        $.key_clause,
      )),
      $._dedent,
    ),

    key_clause: $ => seq('key', $.dotted_name, $._newline),

    subscriber_definition: $ => seq(
      optional('pub'),
      'subscriber',
      field('name', $.identifier),
      'on',
      field('event', $.dotted_name),
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.sem_clause,
        $.where_clause,
        $.queue_clause,
        $.handle_clause,
      )),
      $._dedent,
    ),

    where_clause: $ => seq('where', $.expression, $._newline),

    queue_clause: $ => seq(
      'queue',
      $.expression,
      optional(seq(',', commaSep1($.keyword_argument))),
      $._newline,
    ),

    handle_clause: $ => seq(
      'handle',
      field('name', $.identifier),
      optional(field('effects', $.effect_row)),
      ':',
      field('body', $.block),
    ),

    monitor_definition: $ => seq(
      optional('pub'),
      'monitor',
      field('name', $.identifier),
      'on',
      field('target', $.dotted_name),
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.capture_clause,
        $.baseline_clause,
        $.monitor_test_clause,
        $.on_handler,
      )),
      $._dedent,
    ),

    capture_clause: $ => seq('capture', commaSep1($.expression), $._newline),

    baseline_clause: $ => seq(
      'baseline',
      choice(seq('from', $.identifier), $.string),
      $._newline,
    ),

    monitor_test_clause: $ => seq('test', $.expression, $._newline),

    on_handler: $ => seq(
      'on',
      field('outcome', $.identifier),
      ':',
      field('body', $.block),
    ),

    // --- protocol ---

    protocol_definition: $ => seq(
      optional('pub'),
      'protocol',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1($.protocol_transition),
      $._dedent,
    ),

    protocol_transition: $ => seq(
      field('state', $.identifier),
      ':',
      field('payload', $.type),
      '->',
      field('next', $.identifier),
      repeat(seq('|', field('next', $.identifier))),
      $._newline,
    ),

    // --- collector / worker ---

    collector_definition: $ => seq(
      optional('pub'),
      'collector',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.collector_field,
        $.export_clause,
        $.strict_clause,
      )),
      $._dedent,
    ),

    collector_field: $ => seq(
      field('name', $.identifier),
      ':',
      field('type', $.type),
      optional(seq('mode', field('mode', choice(
        'series', 'histogram', 'stack', 'set', 'counts', 'bag', 'last',
      )))),
      optional(seq('retention', field('retention', $.expression))),
      $._newline,
    ),

    export_clause: $ => seq(
      'export',
      $.dotted_name,
      optional(commaSep1($.keyword_argument)),
      $._newline,
    ),

    strict_clause: $ => seq('strict', $._newline),

    worker_definition: $ => seq(
      optional('pub'),
      'worker',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.lane_clause,
        $.workers_clause,
        $.batch_clause,
        $.merge_clause,
        $.on_error_clause,
        $.budget_clause,
        $.queue_clause,
      )),
      $._dedent,
    ),

    lane_clause: $ => seq('lane', $.identifier, $._newline),
    workers_clause: $ => seq('workers', choice('auto', $.expression), $._newline),
    batch_clause: $ => seq('batch', commaSep1($.keyword_argument), $._newline),
    merge_clause: $ => seq('merge', choice('ordered', 'unordered', 'stable'), $._newline),
    on_error_clause: $ => seq('on_error', choice('fail_fast', 'collect', 'skip'), $._newline),

    // --- args / config / DI ---

    args_definition: $ => seq(
      optional('pub'),
      'args',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1($.arg_item),
      $._dedent,
    ),

    arg_item: $ => seq(
      field('name', $.identifier),
      ':',
      field('type', $.type),
      '=',
      field('value', $.expression),
      $._newline,
    ),

    config_definition: $ => seq(
      optional('pub'),
      'config',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1($._config_item),
      $._dedent,
    ),

    _config_item: $ => choice(
      $.config_source,
      $.config_field,
      $.require_clause,
      $.ensure_clause,
      $.check_clause,
      $.sem_clause,
    ),

    config_source: $ => seq(
      'source',
      choice(
        seq(choice('yaml', 'json', 'toml'), $.expression, optional('optional')),
        seq('env', 'prefix', $.string),
        seq('cli', $.expression),
      ),
      optional(seq('as', field('alias', $.identifier))),
      $._newline,
    ),

    config_field: $ => seq(
      field('name', $.identifier),
      ':',
      choice(
        seq(
          field('type', $.type),
          optional(seq('=', field('default', $.expression))),
          optional(seq('sem', field('sem', $.string))),
          optional(seq('where', field('where', $.expression))),
          $._newline,
        ),
        seq($._newline, $._indent, repeat1($._config_item), $._dedent),
      ),
    ),

    component_definition: $ => seq(
      optional('pub'),
      'component',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.sem_clause,
        $.lifetime_clause,
        $.inject_block,
        $.function_definition,
      )),
      $._dedent,
    ),

    lifetime_clause: $ => seq('lifetime', $.lifetime, $._newline),

    lifetime: $ => choice(
      'transient',
      'singleton',
      seq('scoped', '(', $.identifier, ')'),
    ),

    inject_block: $ => seq(
      'inject',
      ':',
      $._newline,
      $._indent,
      repeat1($.inject_field),
      $._dedent,
    ),

    inject_field: $ => seq(
      field('name', $.identifier),
      ':',
      field('type', $.type),
      optional(seq('named', $.string)),
      optional(seq('=', $.expression)),
      $._newline,
    ),

    provide_definition: $ => seq(
      optional('pub'),
      'provide',
      field('name', $.identifier),
      field('parameters', $.parameters),
      '->',
      field('return_type', $.type),
      optional(seq('lifetime', $.lifetime)),
      ':',
      field('body', $.block),
    ),

    container_definition: $ => seq(
      optional('pub'),
      'container',
      field('name', $.identifier),
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.args_ref,
        $.config_ref,
        $.bind_clause,
        $.expose_clause,
        $.sem_clause,
      )),
      $._dedent,
    ),

    args_ref: $ => seq('args', $.identifier, $._newline),
    config_ref: $ => seq('config', $.identifier, $._newline),

    bind_clause: $ => seq(
      'bind',
      field('type', $.type),
      optional(seq('named', $.string)),
      optional(seq('=', $.expression)),
      optional(seq('lifetime', $.lifetime)),
      $._newline,
    ),

    expose_clause: $ => seq('expose', $.identifier, $._newline),

    // --- bridge ---

    bridge_definition: $ => seq(
      optional('pub'),
      'bridge',
      field('mode', $.dotted_name),
      field('name', $.identifier),
      optional(seq('from', field('source', $.string))),
      ':',
      $._newline,
      $._indent,
      repeat1($._bridge_item),
      $._dedent,
    ),

    _bridge_item: $ => choice(
      $.deps_clause,
      $.link_clause,
      $.checksum_clause,
      $.timeout_ms_clause,
      $.expose_block,
      $.foreign_block,
    ),

    // One `deps` line may pin several requirements; the reference parser reads
    // them as loose directive units, so the separating commas are optional.
    deps_clause: $ => seq('deps', $.string, repeat(seq(optional(','), $.string)), $._newline),

    // The per-request ceiling: exactly one positional base-10 integer, or a
    // quoted string holding one (sema-runtime `interop::bridge_request_timeout`).
    timeout_ms_clause: $ => seq('timeout_ms', choice($.string, $.number), $._newline),

    link_clause: $ => seq(
      'link',
      $.string,
      optional(commaSep1($.keyword_argument)),
      $._newline,
    ),

    checksum_clause: $ => seq('checksum', $.string, $._newline),

    expose_block: $ => choice(
      seq('expose', ':', $._newline, $._indent, repeat1($.function_definition), $._dedent),
      seq('expose', $.function_definition),
    ),

    foreign_block: $ => seq(
      'begin',
      field('language', $.identifier),
      $.foreign_text,
      'end',
      $.identifier,
      $._newline,
    ),

    // --- service / test ---

    service_definition: $ => seq(
      optional('pub'),
      'service',
      field('name', $.identifier),
      'at',
      $.expression,
      ':',
      $._newline,
      $._indent,
      repeat1(choice(
        $.def_signature,
        $.sem_clause,
        $.budget_clause,
        $.use_clause,
      )),
      $._dedent,
    ),

    def_signature: $ => seq(
      'def',
      field('name', $.identifier),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $.type))),
      optional(field('effects', $.effect_row)),
      $._newline,
    ),

    test_definition: $ => seq(
      'test',
      field('name', $.string),
      ':',
      field('body', $.block),
    ),

    // --- equation (§5.28) ---
    // Declaration form `equation name(params) -> T:` and inline `equation:`.
    // The block body is math notation lowered by the reference parser; here it
    // is scanned coarsely (a stream of math tokens per line) so it never yields
    // ERROR nodes while still exposing operators/keywords for highlighting.

    equation_definition: $ => seq(
      optional('pub'),
      'equation',
      optional(seq(
        field('name', $.identifier),
        optional(field('type_parameters', $.type_parameters)),
        field('parameters', $.parameters),
        optional(seq('->', field('return_type', $.type))),
      )),
      ':',
      field('body', $.eq_block),
    ),

    // `theorem name(params):` states a proposition in the same math notation
    // (§5.28, D109). Unlike `equation` it takes no `-> type` — it computes no
    // value — and it rejects `pub`, because it binds no importable name.
    theorem_definition: $ => seq(
      'theorem',
      field('name', $.identifier),
      field('parameters', $.parameters),
      ':',
      field('body', $.eq_block),
    ),

    eq_block: $ => seq(
      $._newline,
      $._indent,
      repeat1($.eq_item),
      $._dedent,
    ),

    eq_item: $ => seq(repeat1($._math_token), $._newline),

    _math_token: $ => choice(
      $.identifier,
      $.number,
      $.string,
      'return',
      // Multi-character ASCII operators (the lexer DFA handles longest match).
      ':=', '..', '->', '<=', '>=', '==', '!=', '//',
      // Single-character ASCII operators / delimiters used in math.
      '+', '-', '*', '/', '%', '^', '=', '<', '>', '!', '?', '|', '_',
      '\\', '(', ')', '[', ']', '{', '}', ',', ':', '.',
      // Unicode math operators (§5.28); codepoints match grammar/math.ebnf.
      // `∑`/`∏` and `⟹`/`⟺` are the alternate spellings the reference lexer
      // normalizes to `Σ`/`Π` and `⇒`/`⇔` (lexer.rs).
      '¬', '²', '×', '＋', '÷', 'Δ', 'Π', 'Σ', '∑', '∏', '⇒', '⇔', '⟹', '⟺',
      '∀', '∂', '∃', '∇', '∈', '∉', '∘', '√', '∛', '∞', '∧', '∨', '∩', '∪',
      '∫', '∮', '≠', '≤', '≥', '⊂', '⊆', '⊕', '⊗', '⊙', '⊇', '∖', '△', '⋂',
      '⋃', '⟨', '⟩', '‖', '→',
    ),

    // --- validate ---

    validate_assignment: $ => seq(
      field('left', $.identifier),
      '=',
      field('right', $.validate_expression),
    ),

    validate_expression: $ => seq(
      'validate',
      field('value', $.expression),
      ':',
      $._newline,
      $._indent,
      repeat1($._statement),
      $._dedent,
    ),

    // ------------------------------------------------------------------
    // Blocks
    // ------------------------------------------------------------------

    block: $ => choice(
      $._simple_statements,
      seq($._newline, $._indent, repeat1($._statement), $._dedent),
    ),

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    expression: $ => choice(
      $.lambda_expression,
      $.conditional_expression,
      $.pipeline_expression,
      $.sim_expression,
      $.semantic_operator,
      $.semantic_not_operator,
      $.xor_operator,
      $.bitnot_operator,
      $.boolean_operator,
      $.finite_set_operator,
      $.not_operator,
      $.comparison_operator,
      $.binary_operator,
      $.unary_operator,
      $.parallel_comprehension_expression,
      $.spawn_expression,
      $.inject_expression,
      $.parallel_expression,
      $.primary_expression,
    ),

    lambda_expression: $ => choice(
      prec.right(PREC.lambda, seq(
        field('parameters', choice($.identifier, $.lambda_parameters)),
        '=>',
        field('body', $.expression),
      )),
      prec.right(PREC.lambda, seq(
        'lambda',
        optional(field('parameters', $.lambda_keyword_parameters)),
        ':',
        field('body', $.expression),
      )),
    ),

    // `then if cond else else_` (§3.1) — right-associative `else` so it chains.
    conditional_expression: $ => prec.right(PREC.conditional, seq(
      field('consequence', $.expression),
      'if',
      field('condition', $.expression),
      'else',
      field('alternative', $.expression),
    )),

    lambda_parameters: $ => seq('(', commaSep($.lambda_parameter), ')'),
    lambda_parameter: $ => seq($.identifier, optional(seq(':', $.type))),
    lambda_keyword_parameters: $ => commaSep1($.identifier),

    pipeline_expression: $ => prec.left(PREC.pipeline, seq(
      field('value', $.expression),
      '|>',
      field('sink', $.expression),
    )),

    sim_expression: $ => prec.left(PREC.sim, seq(
      field('left', $.expression),
      '~=',
      field('right', $.expression),
      optional($.with_judge),
    )),

    with_judge: $ => prec.right(seq('with', commaSep1($.keyword_argument))),

    // Semantic sigil family (§5.30): the `~`-prefixed twins of the strict
    // operators, all deriving model.invoke. `~=` keeps its own rule above so it
    // can carry the `with judge` clause.
    semantic_operator: $ => prec.left(PREC.sim, seq(
      field('left', $.expression),
      field('operator', choice(
        '~!=', '~<=', '~>=', '~<', '~>', '~+', '~-', '~in', '~and', '~or', '~xor',
      )),
      field('right', $.expression),
    )),

    semantic_not_operator: $ => prec(PREC.not, seq(
      '~not', field('argument', $.expression),
    )),

    xor_operator: $ => prec.left(PREC.or, seq(
      field('left', $.expression), 'xor', field('right', $.expression),
    )),

    bitnot_operator: $ => prec(PREC.unary, seq(
      'bitnot', field('argument', $.expression),
    )),

    boolean_operator: $ => choice(
      prec.left(PREC.iff, seq($.expression, '⇔', $.expression)),
      prec.right(PREC.implies, seq($.expression, '⇒', $.expression)),
      prec.left(PREC.or, seq($.expression, choice('or', '∨', '⊕'), $.expression)),
      prec.left(PREC.and, seq($.expression, choice('and', '∧'), $.expression)),
    ),

    not_operator: $ => prec(PREC.not, seq(choice('not', '¬'), $.expression)),

    finite_set_operator: $ => prec.left(PREC.set, seq(
      $.expression,
      field('operator', choice('∪', '∩', '∖', '△')),
      $.expression,
    )),

    comparison_operator: $ => prec.left(PREC.compare, seq(
      $.expression,
      repeat1(seq(
        field('operator', choice('<', '<=', '==', '!=', '>=', '>', 'in', '∈', '∉', '⊆', '⊂', '⊇', seq('not', 'in'), 'is', seq('is', 'not'))),
        $.expression,
      )),
    )),

    binary_operator: $ => choice(
      prec.left(PREC.plus, seq($.expression, field('operator', choice('+', '＋', '-')), $.expression)),
      prec.left(PREC.times, seq($.expression, field('operator', choice('*', '/', '÷', '%', '//')), $.expression)),
      // `**` exponentiation — tighter than `*`, right-associative (§5.29).
      prec.right(PREC.power, seq($.expression, field('operator', '**'), $.expression)),
    ),

    unary_operator: $ => prec(PREC.unary, seq(
      field('operator', choice('-', '+', '＋')),
      field('argument', $.expression),
    )),

    parallel_comprehension_expression: $ => prec.right(
      PREC.postfix + 1,
      seq('parallel', $.list_comprehension),
    ),
    spawn_expression: $ => prec.right(seq('spawn', $.expression)),
    inject_expression: $ => prec.right(seq('inject', $.type)),

    parallel_expression: $ => prec.right(seq(
      'parallel',
      optional('stream'),
      field('collection', $.expression),
      field('operation', choice('map', 'filter', 'find', 'any', 'all', 'reduce')),
      field('function', $.expression),
      repeat($._parallel_option),
    )),

    _parallel_option: $ => choice(
      seq('by', $.expression),
      'ordered',
      'unordered',
      'stable',
      seq('limit', $.expression),
      seq('chunk', $.expression),
      seq('on_error', $.identifier),
      seq('with', $.expression),
    ),

    primary_expression: $ => choice(
      $.identifier,
      $.number,
      $.string,
      $.true,
      $.false,
      $.none,
      $.attribute,
      $.subscript,
      $.semantic_subscript,
      $.call,
      $.try_expression,
      $.list,
      $.list_comprehension,
      $.dictionary,
      $.dictionary_comprehension,
      $.set,
      $.set_comprehension,
      $.tuple,
      $.parenthesized_expression,
    ),

    true: _ => 'true',
    false: _ => 'false',
    none: _ => 'None',

    attribute: $ => prec(PREC.postfix, seq(
      field('object', $.primary_expression),
      '.',
      field('attribute', $.identifier),
    )),

    subscript: $ => prec(PREC.postfix, seq(
      field('value', $.primary_expression),
      '[',
      choice(
        seq(commaSep1(field('subscript', $.expression)), optional(',')),
        field('slice', $.slice),
      ),
      ']',
    )),

    // `start? : stop? [ : step? ]` — Python-style slice (§3.1).
    slice: $ => seq(
      optional(field('start', $.expression)),
      ':',
      optional(field('stop', $.expression)),
      optional(seq(':', optional(field('step', $.expression)))),
    ),

    // Semantic subscript (§5.30): `xs ~[ query ]` selects by meaning.
    semantic_subscript: $ => prec(PREC.postfix, seq(
      field('value', $.primary_expression),
      '~[',
      commaSep1(field('query', $.expression)),
      optional(','),
      ']',
    )),

    call: $ => prec(PREC.postfix, seq(
      field('function', $.primary_expression),
      field('arguments', $.argument_list),
    )),

    try_expression: $ => prec(PREC.postfix, seq($.primary_expression, '?')),

    argument_list: $ => seq(
      '(',
      commaSep(choice(
        $.expression,
        $.typed_argument,
        $.keyword_argument,
        $.generator_argument,
        $.spread_element,
      )),
      optional(','),
      ')',
    ),

    // `...expr` spread §5.29 — syntactic position in list literals and call args.
    spread_element: $ => seq('...', field('value', $.expression)),

    keyword_argument: $ => seq(
      field('name', $.identifier),
      '=',
      field('value', $.expression),
    ),

    // `@inject(name: Type)` — a typed dependency binding in a decorator's args (§5.53).
    typed_argument: $ => seq(
      field('name', $.identifier),
      ':',
      field('type', $.type),
    ),

    generator_argument: $ => seq(
      $.expression,
      repeat1($.for_in_clause),
    ),

    for_in_clause: $ => seq(
      'for',
      field('left', $._for_targets),
      'in',
      field('right', $.expression),
      optional(seq('if', field('condition', $.expression))),
    ),

    list: $ => seq('[', commaSep(choice($.expression, $.spread_element)), optional(','), ']'),

    list_comprehension: $ => seq(
      '[',
      field('body', $.expression),
      repeat1($.for_in_clause),
      ']',
    ),

    dictionary: $ => seq(
      '{',
      commaSep(seq(
        field('key', $.expression),
        ':',
        field('value', $.expression),
      )),
      optional(','),
      '}',
    ),

    dictionary_comprehension: $ => seq(
      '{',
      field('key', $.expression),
      ':',
      field('value', $.expression),
      repeat1($.for_in_clause),
      '}',
    ),

    set: $ => seq(
      '{',
      commaSep1(choice($.expression, $.spread_element)),
      optional(','),
      '}',
    ),

    set_comprehension: $ => seq(
      '{',
      field('body', $.expression),
      repeat1($.for_in_clause),
      '}',
    ),

    tuple: $ => seq(
      '(',
      optional(seq(
        $.expression,
        ',',
        commaSep($.expression),
        optional(','),
      )),
      ')',
    ),

    parenthesized_expression: $ => seq('(', $.expression, ')'),

    // ------------------------------------------------------------------
    // Strings
    // ------------------------------------------------------------------

    string: $ => seq(
      $.string_start,
      repeat(choice($.interpolation, alias($._string_content, $.string_content))),
      $.string_end,
    ),

    interpolation: $ => seq(
      '{',
      field('expression', $.expression),
      optional(field('format', $.format_specifier)),
      '}',
    ),

    // `{x:>8.2f}` — the `:` and everything up to the closing `}` is an opaque
    // format spec (the real lexer splits on the first top-level `:`). Only
    // valid after the interpolation expression has reduced, so it never
    // competes with dictionary/lambda/slice colons.
    format_specifier: _ => token(seq(':', /[^{}\n]*/)),

    // ------------------------------------------------------------------
    // Types & names
    // ------------------------------------------------------------------

    type: $ => choice(
      $.generic_type,
      $.dotted_name,
    ),

    generic_type: $ => seq(
      field('name', $.dotted_name),
      '[',
      commaSep1($.type),
      optional(','),
      ']',
    ),

    dotted_name: $ => sep1($.identifier, '.'),

    // ------------------------------------------------------------------
    // Terminals
    // ------------------------------------------------------------------

    identifier: _ => /[_\p{XID_Start}][_\p{XID_Continue}]*/u,

    number: _ => token(seq(
      /[0-9][0-9_]*/,
      optional(seq('.', /[0-9][0-9_]*/)),
      optional(seq(/[eE]/, optional(/[+-]/), /[0-9]+/)),
    )),

    comment: _ => token(seq('#', /.*/)),
  },
});

function commaSep1(rule) {
  return seq(rule, repeat(seq(',', rule)));
}

function commaSep(rule) {
  return optional(commaSep1(rule));
}

function sep1(rule, separator) {
  return seq(rule, repeat(seq(separator, rule)));
}
