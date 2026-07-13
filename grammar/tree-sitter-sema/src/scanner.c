// External scanner for the Sema tree-sitter grammar.
//
// Responsibilities:
//   * Python-style significant indentation (NEWLINE / INDENT / DEDENT),
//     structurally modeled on the approach used by tree-sitter-python's
//     scanner (zero-width layout tokens, comment-line indent suppression),
//     re-implemented from scratch for Sema.
//   * String scanning: plain, f/rf/fr, r, re and sql prefixed strings over
//     either quote character ("…" / '…') plus the triple-quoted variants
//     ("""…""" / '''…'''). f/rf/fr/sql strings support {expr} interpolation
//     with {{ }} escapes; r/rf/fr/re bodies are raw (backslashes literal; a
//     backslash still keeps an immediately following delimiter from
//     terminating, Python's raw rule). Triple bodies are always raw.
//   * Raw foreign source blocks: `begin <lang> ... end <lang>` inside bridge
//     declarations. Everything between the header line and the terminator
//     line is captured as one opaque FOREIGN_TEXT token.

#include "tree_sitter/parser.h"

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

enum TokenType {
  NEWLINE,
  INDENT,
  DEDENT,
  STRING_START,
  STRING_CONTENT,
  STRING_END,
  FOREIGN_TEXT,
  ERROR_SENTINEL,
};

#define MAX_INDENT_DEPTH 64
#define MAX_STRING_DEPTH 16

#define FLAG_TRIPLE 1u
#define FLAG_INTERP 2u
#define FLAG_RAW 4u
#define FLAG_SQUOTE 8u  // delimiter is ' instead of "

typedef struct {
  uint16_t indents[MAX_INDENT_DEPTH];
  uint32_t indent_count;
  uint8_t delimiters[MAX_STRING_DEPTH];
  uint32_t delimiter_count;
} Scanner;

static inline void advance_sema(TSLexer *lexer) { lexer->advance(lexer, false); }
static inline void skip_sema(TSLexer *lexer) { lexer->advance(lexer, true); }

// --- string content / end -------------------------------------------------

static bool scan_string_body(Scanner *scanner, TSLexer *lexer) {
  uint8_t flags = scanner->delimiters[scanner->delimiter_count - 1];
  bool triple = (flags & FLAG_TRIPLE) != 0;
  bool interp = (flags & FLAG_INTERP) != 0;
  bool raw = (flags & FLAG_RAW) != 0;
  int32_t quote = (flags & FLAG_SQUOTE) != 0 ? '\'' : '"';
  bool has_content = false;

  lexer->mark_end(lexer);
  for (;;) {
    if (lexer->eof(lexer)) {
      break;
    }
    int32_t c = lexer->lookahead;
    if (interp && c == '{') {
      advance_sema(lexer);
      if (lexer->lookahead == '{') {  // escaped "{{" stays literal content
        advance_sema(lexer);
        has_content = true;
        lexer->mark_end(lexer);
        continue;
      }
      // Interpolation start: stop before '{' (mark_end precedes it) so the
      // internal lexer can produce the '{' token.
      if (has_content) {
        lexer->result_symbol = STRING_CONTENT;
        return true;
      }
      return false;
    }
    if (interp && c == '}') {
      advance_sema(lexer);
      if (lexer->lookahead == '}') {  // escaped "}}"
        advance_sema(lexer);
      }
      has_content = true;
      lexer->mark_end(lexer);
      continue;
    }
    if (c == quote) {
      if (triple) {
        advance_sema(lexer);
        if (lexer->lookahead == quote) {
          advance_sema(lexer);
          if (lexer->lookahead == quote) {
            if (has_content) {  // emit content first; terminator on next call
              lexer->result_symbol = STRING_CONTENT;
              return true;
            }
            advance_sema(lexer);
            lexer->mark_end(lexer);
            scanner->delimiter_count--;
            lexer->result_symbol = STRING_END;
            return true;
          }
        }
        // one or two quotes inside a triple-quoted string: plain content
        has_content = true;
        lexer->mark_end(lexer);
        continue;
      }
      if (has_content) {
        lexer->result_symbol = STRING_CONTENT;
        return true;
      }
      advance_sema(lexer);
      lexer->mark_end(lexer);
      scanner->delimiter_count--;
      lexer->result_symbol = STRING_END;
      return true;
    }
    if (c == '\\' && !triple) {
      if (raw) {
        // Raw rule (mirrors the real lexer): the backslash is literal
        // content, and it additionally keeps an immediately following
        // delimiter from terminating the string (both characters kept).
        advance_sema(lexer);
        if (lexer->lookahead == quote) {
          advance_sema(lexer);
        }
      } else {
        // Non-raw: skip the escape pair (\n, \t, \", \{, \<newline>, ...).
        advance_sema(lexer);
        if (!lexer->eof(lexer)) {
          advance_sema(lexer);
        }
      }
      has_content = true;
      lexer->mark_end(lexer);
      continue;
    }
    if (c == '\n' && !triple) {
      break;  // unterminated single-line string
    }
    advance_sema(lexer);
    has_content = true;
    lexer->mark_end(lexer);
  }

  if (has_content) {
    lexer->result_symbol = STRING_CONTENT;
    return true;
  }
  return false;
}

// --- foreign blocks ---------------------------------------------------------

static bool scan_foreign_text(TSLexer *lexer) {
  bool consumed_line = false;
  lexer->mark_end(lexer);
  for (;;) {
    if (lexer->eof(lexer)) {
      break;
    }
    // Peek the start of the line: optional whitespace then possibly `end `.
    while (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
      advance_sema(lexer);
    }
    if (lexer->lookahead == 'e') {
      advance_sema(lexer);
      if (lexer->lookahead == 'n') {
        advance_sema(lexer);
        if (lexer->lookahead == 'd') {
          advance_sema(lexer);
          if (lexer->lookahead == ' ' || lexer->lookahead == '\t') {
            // Terminator line: exclude it (mark_end is still at the previous
            // line's end).
            if (consumed_line) {
              lexer->result_symbol = FOREIGN_TEXT;
              return true;
            }
            return false;
          }
        }
      }
    }
    // Regular content line (or the newline right after `begin <lang>`).
    while (!lexer->eof(lexer) && lexer->lookahead != '\n') {
      advance_sema(lexer);
    }
    if (!lexer->eof(lexer)) {
      advance_sema(lexer);  // consume the newline
    }
    lexer->mark_end(lexer);
    consumed_line = true;
  }
  if (consumed_line) {
    lexer->result_symbol = FOREIGN_TEXT;
    return true;
  }
  return false;
}

// --- main scan --------------------------------------------------------------

static bool scan_sema(Scanner *scanner, TSLexer *lexer, const bool *valid_symbols) {
  bool error_recovery = valid_symbols[ERROR_SENTINEL];

  if ((valid_symbols[STRING_CONTENT] || valid_symbols[STRING_END]) &&
      scanner->delimiter_count > 0) {
    return scan_string_body(scanner, lexer);
  }

  if (valid_symbols[FOREIGN_TEXT] && !error_recovery) {
    return scan_foreign_text(lexer);
  }

  // Layout: measure indentation across newlines, blank lines and
  // comment-only lines. All consumption uses skip() and mark_end stays at the
  // start, so any emitted layout token is zero-width and comments are later
  // re-lexed as ordinary extras.
  lexer->mark_end(lexer);

  bool found_end_of_line = false;
  uint32_t indent_length = 0;
  int32_t first_comment_indent_length = -1;
  for (;;) {
    int32_t c = lexer->lookahead;
    if (c == '\n') {
      found_end_of_line = true;
      indent_length = 0;
      skip_sema(lexer);
    } else if (c == ' ') {
      indent_length++;
      skip_sema(lexer);
    } else if (c == '\r' || c == '\f') {
      indent_length = 0;
      skip_sema(lexer);
    } else if (c == '\t') {
      indent_length += 8;
      skip_sema(lexer);
    } else if (c == '#') {
      if (!found_end_of_line) {
        // Trailing comment after code: let the internal lexer emit it as an
        // ordinary `comment` extra, then we get called again at the newline.
        break;
      }
      if (first_comment_indent_length == -1) {
        first_comment_indent_length = (int32_t)indent_length;
      }
      while (!lexer->eof(lexer) && lexer->lookahead != '\n') {
        skip_sema(lexer);
      }
    } else if (lexer->eof(lexer)) {
      indent_length = 0;
      found_end_of_line = true;
      break;
    } else {
      break;
    }
  }

  if (found_end_of_line) {
    if (scanner->indent_count > 0) {
      uint16_t current_indent = scanner->indents[scanner->indent_count - 1];
      if (valid_symbols[INDENT] && !error_recovery &&
          indent_length > current_indent &&
          scanner->indent_count < MAX_INDENT_DEPTH) {
        scanner->indents[scanner->indent_count++] = (uint16_t)indent_length;
        lexer->result_symbol = INDENT;
        return true;
      }
      if (valid_symbols[DEDENT] && indent_length < current_indent &&
          first_comment_indent_length < (int32_t)current_indent &&
          scanner->indent_count > 1) {
        scanner->indent_count--;
        lexer->result_symbol = DEDENT;
        return true;
      }
    }
    if (valid_symbols[NEWLINE]) {
      lexer->result_symbol = NEWLINE;
      return true;
    }
  }

  // String start (possibly after leading whitespace skipped above). Prefixes
  // (lowercase, quote immediately adjacent): f  fr  r  rf  re  sql — over
  // either quote character, single or triple. Anything else (uppercase or
  // unknown prefixes) is left to the internal lexer as an identifier.
  if (valid_symbols[STRING_START]) {
    uint8_t flags = 0;
    int32_t c = lexer->lookahead;
    if (c == 'f') {
      advance_sema(lexer);
      flags = FLAG_INTERP;
      if (lexer->lookahead == 'r') {  // fr'…' — raw f-string
        advance_sema(lexer);
        flags |= FLAG_RAW;
      }
    } else if (c == 'r') {
      advance_sema(lexer);
      flags = FLAG_RAW;
      if (lexer->lookahead == 'e') {  // re'…' — raw regex literal
        advance_sema(lexer);
      } else if (lexer->lookahead == 'f') {  // rf'…' — raw f-string
        advance_sema(lexer);
        flags |= FLAG_INTERP;
      }
      // bare r'…' — raw string
    } else if (c == 's') {
      advance_sema(lexer);
      if (lexer->lookahead != 'q') return false;
      advance_sema(lexer);
      if (lexer->lookahead != 'l') return false;
      advance_sema(lexer);
      flags = FLAG_INTERP;
    }
    int32_t quote = lexer->lookahead;
    if (quote != '"' && quote != '\'') {
      return false;
    }
    if (quote == '\'') {
      flags |= FLAG_SQUOTE;
    }
    if (scanner->delimiter_count >= MAX_STRING_DEPTH) {
      return false;
    }
    advance_sema(lexer);
    lexer->mark_end(lexer);
    if (lexer->lookahead == quote) {
      advance_sema(lexer);
      if (lexer->lookahead == quote) {
        advance_sema(lexer);
        lexer->mark_end(lexer);
        flags |= FLAG_TRIPLE;
      }
      // exactly two quotes: an empty single-quoted string; mark_end stays
      // after the first quote so the second becomes STRING_END.
    }
    scanner->delimiters[scanner->delimiter_count++] = flags;
    lexer->result_symbol = STRING_START;
    return true;
  }

  return false;
}

// --- lifecycle --------------------------------------------------------------

void *tree_sitter_sema_external_scanner_create(void) {
  Scanner *scanner = (Scanner *)calloc(1, sizeof(Scanner));
  scanner->indent_count = 1;
  scanner->indents[0] = 0;
  return scanner;
}

void tree_sitter_sema_external_scanner_destroy(void *payload) {
  free(payload);
}

unsigned tree_sitter_sema_external_scanner_serialize(void *payload, char *buffer) {
  Scanner *scanner = (Scanner *)payload;
  unsigned size = 0;
  buffer[size++] = (char)scanner->delimiter_count;
  for (uint32_t i = 0; i < scanner->delimiter_count; i++) {
    buffer[size++] = (char)scanner->delimiters[i];
  }
  for (uint32_t i = 0; i < scanner->indent_count && size + 1 < TREE_SITTER_SERIALIZATION_BUFFER_SIZE; i++) {
    buffer[size++] = (char)(scanner->indents[i] & 0xff);
    buffer[size++] = (char)((scanner->indents[i] >> 8) & 0xff);
  }
  return size;
}

void tree_sitter_sema_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  Scanner *scanner = (Scanner *)payload;
  scanner->delimiter_count = 0;
  scanner->indent_count = 1;
  scanner->indents[0] = 0;
  if (length == 0) {
    return;
  }
  unsigned size = 0;
  scanner->delimiter_count = (uint8_t)buffer[size++];
  for (uint32_t i = 0; i < scanner->delimiter_count; i++) {
    scanner->delimiters[i] = (uint8_t)buffer[size++];
  }
  uint32_t indent_count = 0;
  while (size + 1 < length + 1 && size + 2 <= length && indent_count < MAX_INDENT_DEPTH) {
    uint16_t low = (uint16_t)(uint8_t)buffer[size++];
    uint16_t high = (uint16_t)(uint8_t)buffer[size++];
    scanner->indents[indent_count++] = (uint16_t)(low | (high << 8));
  }
  if (indent_count > 0) {
    scanner->indent_count = indent_count;
  }
}

bool tree_sitter_sema_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
  return scan_sema((Scanner *)payload, lexer, valid_symbols);
}
