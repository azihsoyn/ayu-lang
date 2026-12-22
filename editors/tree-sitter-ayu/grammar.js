/**
 * Ayu for tree-sitter, for colouring and nothing more.
 *
 * It reads a file as the lexer does: tokens, with what is between brackets
 * nested. It does not know the language's declarations and expressions, so
 * a file that does not compile yet, or uses syntax newer than this grammar,
 * is still coloured. What a name is (a function, a keyword that is only one
 * in its place) is told by its neighbours, in queries/highlights.scm.
 */
module.exports = grammar({
  name: "ayu",

  extras: ($) => [/\s/, $.doc_comment, $.comment],

  word: ($) => $.identifier,

  rules: {
    source_file: ($) => repeat($._item),

    _item: ($) => choice($.block, $.parens, $.brackets, $.splice, $._token),

    block: ($) => seq("{", repeat($._item), "}"),
    parens: ($) => seq("(", repeat($._item), ")"),
    brackets: ($) => seq("[", repeat($._item), "]"),
    // A value in markup, outside a string: `<p class=${name}>`.
    splice: ($) => seq("${", repeat($._item), "}"),

    // `select`, `where`, `in`, `with` and `else` are names right after a `.` or `fn` (SPEC §3).
    _named: ($) => prec(1, seq(choice(".", "fn"), alias(choice("select", "where", "in", "with", "else"), $.identifier))),

    _token: ($) =>
      choice(
        $._named,
        $.string,
        $.char,
        $.float,
        $.integer,
        $.boolean,
        $.hole,
        $.type_identifier,
        $.identifier,
        $._keyword,
        $.operator,
        $._punctuation,
      ),

    // The reserved words (SPEC §3): the keywords and the words that start an
    // item. Those that are words only in their place (`as`, `derives`, ...)
    // are identifiers here.
    _keyword: (_) =>
      choice(
        "fn",
        "pub",
        "let",
        "var",
        "if",
        "else",
        "match",
        "while",
        "for",
        "in",
        "return",
        "break",
        "continue",
        "with",
        "requires",
        "ensures",
        "invariant",
        "decreases",
        "where",
        "spawn",
        "school",
        "select",
        "struct",
        "enum",
        "trait",
        "impl",
        "newtype",
        "const",
        "capability",
        "extern",
        "import",
        "test",
        "bench",
      ),

    boolean: (_) => choice("true", "false"),

    identifier: (_) => /[a-z_][A-Za-z0-9_]*/,
    // Types, traits, variants and capabilities start with an upper-case letter.
    type_identifier: (_) => /[A-Z][A-Za-z0-9_]*/,

    // A typed hole: `?name`.
    hole: (_) => token(/\?[a-z_][A-Za-z0-9_]*/),

    float: (_) => token(/[0-9][0-9_]*\.[0-9][0-9_]*([eE][+-]?[0-9]+)?|[0-9][0-9_]*[eE][+-]?[0-9]+/),
    integer: (_) => token(/0x[0-9a-fA-F_]+|0b[01_]+|[0-9][0-9_]*/),

    char: (_) => token(/'([^'\\\n]|\\(u\{[0-9a-fA-F]+\}|.))'/),

    // "text ${expression} text", and a template, t"...".
    string: ($) =>
      seq(
        choice('"', 't"'),
        repeat(choice($.string_content, $.escape, $.interpolation)),
        '"',
      ),
    string_content: (_) => choice(token.immediate(prec(1, /[^"\\$]+/)), token.immediate("$")),
    escape: (_) => token.immediate(/\\(u\{[0-9a-fA-F]+\}|.)/),
    interpolation: ($) => seq(token.immediate("${"), repeat($._item), "}"),

    operator: (_) =>
      choice(
        "|>",
        "..=",
        "..",
        "->",
        "=>",
        "==",
        "!=",
        "<=",
        ">=",
        "<",
        ">",
        "&&",
        "||",
        "!",
        "=",
        "+=",
        "-=",
        "*=",
        "/=",
        "+",
        "-",
        "*",
        "/",
        "%",
        "?",
        "|",
        "&",
        "^",
      ),

    _punctuation: (_) => choice(".", ",", ":", ";", "@", "#", "$"),

    doc_comment: (_) => token(seq("///", /[^\n]*/)),
    comment: (_) => token(seq("//", /[^\n]*/)),
  },
});
