//! Immutable, project-confined source snapshots for declarative bridges.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use sema_core::ast::{BridgeDecl, Directive, StmtKind};
use sha2::{Digest, Sha256};

use crate::interop::{live_bridge_family, LiveBridgeFamily};

pub(crate) const MAX_SCRIPT_SOURCE_BYTES: usize = 1 << 20;
pub(crate) const MAX_C_SOURCE_BYTES: usize = 16 << 20;
pub(crate) const MAX_C_LIBRARY_BYTES: usize = 128 << 20;
const MAX_BRIDGE_PATH_BYTES: usize = 4096;
const MAX_C_CLOSURE_BYTES: usize = 64 << 20;
const MAX_C_INCLUDE_DEPTH: usize = 32;
const MAX_C_INCLUDES: usize = 256;

#[derive(Clone)]
pub(crate) struct BridgeSourceSnapshot {
    pub logical_path: String,
    pub kind: &'static str,
    pub sha256: String,
    pub bytes: Rc<[u8]>,
}

impl BridgeSourceSnapshot {
    fn new(logical_path: String, kind: &'static str, bytes: Vec<u8>) -> Self {
        let mut digest = Sha256::new();
        digest.update(&bytes);
        Self {
            logical_path,
            kind,
            sha256: format!("{:x}", digest.finalize()),
            bytes: Rc::from(bytes),
        }
    }

    pub(crate) fn text(&self) -> Result<&str, String> {
        std::str::from_utf8(&self.bytes).map_err(|_| {
            format!(
                "BridgeSourceError: {} is not valid UTF-8",
                self.logical_path
            )
        })
    }
}

pub(crate) fn snapshot_bridge_decl(
    root: &Path,
    module: &str,
    decl: &BridgeDecl,
) -> Result<Option<BridgeSourceSnapshot>, String> {
    let Some(family) = live_bridge_family(&decl.mode) else {
        return Ok(None);
    };
    let inline_sources = decl
        .items
        .iter()
        .filter_map(|statement| match &statement.kind {
            StmtKind::Foreign { lang, text } => Some((lang.as_str(), text.as_str())),
            _ => None,
        })
        .collect::<Vec<_>>();
    if inline_sources.len() > 1 {
        return Err(format!(
            "BridgeSourceError: bridge {} may declare only one inline foreign source",
            decl.name
        ));
    }
    let inline = inline_sources.first().copied();
    let link = link_directive(decl)?;
    validate_symbol_directives(decl, family)?;
    if family != LiveBridgeFamily::C && link.is_some() {
        return Err(format!(
            "BridgeSourceError: bridge mode {} does not support `link`",
            decl.mode
        ));
    }
    if inline.is_some() && decl.from.is_some() {
        return Err(format!(
            "BridgeSourceError: bridge {} cannot declare both `from` and inline source",
            decl.name
        ));
    }
    if family == LiveBridgeFamily::C && link.is_some() && (inline.is_some() || decl.from.is_some())
    {
        return Err(format!(
            "BridgeSourceError: C bridge {} cannot combine executable source with `link`",
            decl.name
        ));
    }
    if let Some((lang, text)) = inline {
        if !inline_language_matches(family, lang) {
            return Err(format!(
                "BridgeSourceError: bridge mode {} cannot execute an inline {lang} block",
                decl.mode
            ));
        }
        let bytes = text.as_bytes();
        if bytes.len() > source_limit(family) {
            return Err(source_limit_error(
                &format!("inline/{module}/{}/{lang}", decl.name),
                source_limit(family),
            ));
        }
        let snapshot = BridgeSourceSnapshot::new(
            format!("inline/{module}/{}/{lang}", decl.name),
            inline_source_kind(family, lang),
            bytes.to_vec(),
        );
        validate_script_source(family, &snapshot)?;
        return Ok(Some(snapshot));
    }
    if family == LiveBridgeFamily::C {
        if let Some((path, digest)) = link {
            let Some(digest) = digest else {
                return Err(
                    "BridgeSourceError: prebuilt C libraries require an explicit sha256".into(),
                );
            };
            let expected_extension = std::env::consts::DLL_EXTENSION;
            if Path::new(&path)
                .extension()
                .and_then(|value| value.to_str())
                != Some(expected_extension)
            {
                return Err(format!(
                    "BridgeSourceError: prebuilt C library must use the .{expected_extension} extension"
                ));
            }
            let snapshot = snapshot_bridge_file(root, &path, "c-prebuilt", MAX_C_LIBRARY_BYTES)?;
            validate_sha256(&digest, &snapshot.sha256)?;
            return Ok(Some(snapshot));
        }
    }
    let raw = match family {
        LiveBridgeFamily::Python | LiveBridgeFamily::JavaScript => decl.from.clone(),
        LiveBridgeFamily::C => c_source_path(decl)?,
    };
    let Some(raw) = raw else {
        return Err(format!(
            "BridgeSourceError: bridge {} has no executable source",
            decl.name
        ));
    };
    let snapshot = if family == LiveBridgeFamily::C {
        snapshot_c_source(root, &raw)?
    } else {
        let kind = file_source_kind(family, &raw)?;
        snapshot_bridge_file(root, &raw, kind, source_limit(family))?
    };
    validate_script_source(family, &snapshot)?;
    Ok(Some(snapshot))
}

fn validate_script_source(
    family: LiveBridgeFamily,
    snapshot: &BridgeSourceSnapshot,
) -> Result<(), String> {
    if family == LiveBridgeFamily::C {
        let text = snapshot.text()?;
        let mut block_comment = false;
        for line in text.split_inclusive('\n') {
            if matches!(
                c_source_directive(line, &mut block_comment)?,
                CSourceDirective::QuotedInclude(_)
            ) {
                return Err(
                    "BridgeSourceError: inline C source cannot use project-local quoted includes"
                        .into(),
                );
            }
        }
        if block_comment {
            return Err("BridgeSourceError: unterminated C block comment".into());
        }
        return Ok(());
    }
    let text = snapshot.text()?;
    if family == LiveBridgeFamily::JavaScript {
        validate_javascript_dependencies(text)?;
    }
    Ok(())
}

fn validate_javascript_dependencies(source: &str) -> Result<(), String> {
    #[derive(Clone, Copy)]
    enum Mode {
        Code,
        SingleQuoted,
        DoubleQuoted,
        Template,
        LineComment,
        BlockComment,
    }

    #[derive(Clone, Debug)]
    enum Token {
        Word(String),
        Punct(u8),
        Value,
    }

    fn regex_allowed(tokens: &[Token]) -> bool {
        let postfix = tokens.len() >= 3
            && matches!(
                (&tokens[tokens.len() - 2], &tokens[tokens.len() - 1]),
                (Token::Punct(b'+'), Token::Punct(b'+')) | (Token::Punct(b'-'), Token::Punct(b'-'))
            )
            && matches!(
                &tokens[tokens.len() - 3],
                Token::Word(_) | Token::Value | Token::Punct(b')' | b']' | b'}')
            );
        if postfix {
            return false;
        }
        match tokens.last() {
            None => true,
            Some(Token::Punct(byte)) => !matches!(byte, b')' | b']' | b'}'),
            Some(Token::Word(word)) => matches!(
                word.as_str(),
                "await"
                    | "case"
                    | "delete"
                    | "do"
                    | "else"
                    | "in"
                    | "instanceof"
                    | "new"
                    | "of"
                    | "return"
                    | "throw"
                    | "typeof"
                    | "void"
                    | "yield"
            ),
            Some(Token::Value) => false,
        }
    }

    fn method_name(tokens: &[Token], index: usize) -> bool {
        if !matches!(
            tokens.get(index.wrapping_sub(1)),
            Some(Token::Punct(b'{' | b','))
        ) || !matches!(tokens.get(index + 1), Some(Token::Punct(b'(')))
        {
            return false;
        }
        let mut cursor = index + 1;
        let mut depth = 0usize;
        while cursor < tokens.len() {
            match tokens[cursor] {
                Token::Punct(b'(') => depth += 1,
                Token::Punct(b')') => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(tokens.get(cursor + 1), Some(Token::Punct(b'{')));
                    }
                }
                _ => {}
            }
            cursor += 1;
        }
        false
    }

    fn member_or_property(tokens: &[Token], index: usize) -> bool {
        matches!(tokens.get(index.wrapping_sub(1)), Some(Token::Punct(b'.')))
            || matches!(tokens.get(index + 1), Some(Token::Punct(b':')))
            || method_name(tokens, index)
    }

    let bytes = source.as_bytes();
    let mut modes = vec![Mode::Code];
    let mut template_braces = Vec::new();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        // Only template `${` scopes pop a `Code` mode, and each pops its own.
        let Some(&mode) = modes.last() else {
            return Err("BridgeSourceError: JavaScript scanner closed its outermost scope".into());
        };
        match mode {
            Mode::SingleQuoted | Mode::DoubleQuoted => {
                let quote = if matches!(modes.last(), Some(Mode::SingleQuoted)) {
                    b'\''
                } else {
                    b'"'
                };
                if bytes[index] == b'\\' {
                    index = (index + 2).min(bytes.len());
                } else if bytes[index] == quote {
                    modes.pop();
                    tokens.push(Token::Value);
                    index += 1;
                } else {
                    index += 1;
                }
            }
            Mode::Template => {
                if bytes[index] == b'\\' {
                    index = (index + 2).min(bytes.len());
                } else if bytes[index] == b'`' {
                    modes.pop();
                    tokens.push(Token::Value);
                    index += 1;
                } else if bytes[index..].starts_with(b"${") {
                    modes.push(Mode::Code);
                    template_braces.push(1usize);
                    index += 2;
                } else {
                    index += 1;
                }
            }
            Mode::LineComment => {
                if bytes[index] == b'\n' {
                    modes.pop();
                }
                index += 1;
            }
            Mode::BlockComment => {
                if bytes[index..].starts_with(b"*/") {
                    modes.pop();
                    index += 2;
                } else {
                    index += 1;
                }
            }
            Mode::Code => {
                if bytes[index..].starts_with(b"//") {
                    modes.push(Mode::LineComment);
                    index += 2;
                } else if bytes[index..].starts_with(b"/*") {
                    modes.push(Mode::BlockComment);
                    index += 2;
                } else if bytes[index] == b'/' && regex_allowed(&tokens) {
                    index += 1;
                    let mut class = false;
                    let mut closed = false;
                    while index < bytes.len() {
                        match bytes[index] {
                            b'\\' => index = (index + 2).min(bytes.len()),
                            b'[' if !class => {
                                class = true;
                                index += 1;
                            }
                            b']' if class => {
                                class = false;
                                index += 1;
                            }
                            b'/' if !class => {
                                closed = true;
                                index += 1;
                                break;
                            }
                            b'\n' | b'\r' => break,
                            _ => index += 1,
                        }
                    }
                    if !closed {
                        return Err("BridgeSourceError: unterminated JavaScript regex".into());
                    }
                    while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
                        index += 1;
                    }
                    tokens.push(Token::Value);
                } else if bytes[index] == b'\'' {
                    modes.push(Mode::SingleQuoted);
                    index += 1;
                } else if bytes[index] == b'"' {
                    modes.push(Mode::DoubleQuoted);
                    index += 1;
                } else if bytes[index] == b'`' {
                    modes.push(Mode::Template);
                    index += 1;
                } else if let Some(depth) =
                    template_braces.last_mut().filter(|_| bytes[index] == b'{')
                {
                    *depth += 1;
                    index += 1;
                } else if let Some(depth) =
                    template_braces.last_mut().filter(|_| bytes[index] == b'}')
                {
                    *depth -= 1;
                    index += 1;
                    if *depth == 0 {
                        template_braces.pop();
                        modes.pop();
                    }
                } else if bytes[index].is_ascii_alphabetic() || matches!(bytes[index], b'_' | b'$')
                {
                    let start = index;
                    index += 1;
                    while index < bytes.len()
                        && (bytes[index].is_ascii_alphanumeric()
                            || matches!(bytes[index], b'_' | b'$'))
                    {
                        index += 1;
                    }
                    tokens.push(Token::Word(source[start..index].to_string()));
                } else if bytes[index].is_ascii_digit() {
                    index += 1;
                    while index < bytes.len()
                        && (bytes[index].is_ascii_alphanumeric()
                            || matches!(bytes[index], b'.' | b'_'))
                    {
                        index += 1;
                    }
                    tokens.push(Token::Value);
                } else {
                    if !bytes[index].is_ascii_whitespace() {
                        tokens.push(Token::Punct(bytes[index]));
                    }
                    index += 1;
                }
            }
        }
    }
    if matches!(modes.last(), Some(Mode::LineComment)) {
        modes.pop();
    }
    if modes.len() != 1 || !matches!(modes[0], Mode::Code) || !template_braces.is_empty() {
        return Err("BridgeSourceError: unterminated JavaScript literal or comment".into());
    }
    for (index, token) in tokens.iter().enumerate() {
        let Token::Word(word) = token else {
            continue;
        };
        if word == "import" && !member_or_property(&tokens, index) {
            return Err(
                "BridgeSourceError: js.component external module dependencies are disabled".into(),
            );
        }
        if word != "export" || member_or_property(&tokens, index) {
            continue;
        }
        let mut cursor = index + 1;
        if matches!(tokens.get(cursor), Some(Token::Word(word)) if word == "type") {
            cursor += 1;
        }
        if matches!(tokens.get(cursor), Some(Token::Punct(b'*'))) {
            return Err(
                "BridgeSourceError: js.component external module dependencies are disabled".into(),
            );
        }
        if !matches!(tokens.get(cursor), Some(Token::Punct(b'{'))) {
            continue;
        }
        let mut depth = 0usize;
        while cursor < tokens.len() {
            match &tokens[cursor] {
                Token::Punct(b'{') => depth += 1,
                Token::Punct(b'}') => {
                    depth -= 1;
                    if depth == 0 {
                        cursor += 1;
                        break;
                    }
                }
                _ => {}
            }
            cursor += 1;
        }
        if matches!(tokens.get(cursor), Some(Token::Word(word)) if word == "from") {
            return Err(
                "BridgeSourceError: js.component external module dependencies are disabled".into(),
            );
        }
    }
    Ok(())
}

fn inline_language_matches(family: LiveBridgeFamily, lang: &str) -> bool {
    match family {
        LiveBridgeFamily::Python => lang == "python",
        LiveBridgeFamily::JavaScript => matches!(lang, "js" | "javascript" | "ts" | "typescript"),
        LiveBridgeFamily::C => lang == "c",
    }
}

fn source_kind(family: LiveBridgeFamily) -> &'static str {
    match family {
        LiveBridgeFamily::Python => "python",
        LiveBridgeFamily::JavaScript => "javascript",
        LiveBridgeFamily::C => "c-source",
    }
}

fn inline_source_kind(family: LiveBridgeFamily, lang: &str) -> &'static str {
    if family == LiveBridgeFamily::JavaScript && matches!(lang, "ts" | "typescript") {
        "typescript"
    } else {
        source_kind(family)
    }
}

fn file_source_kind(family: LiveBridgeFamily, raw: &str) -> Result<&'static str, String> {
    if family != LiveBridgeFamily::JavaScript {
        return Ok(source_kind(family));
    }
    match Path::new(raw).extension().and_then(|value| value.to_str()) {
        Some("ts" | "mts") => Ok("typescript"),
        Some("js" | "mjs") => Ok("javascript"),
        _ => Err(
            "BridgeSourceError: JavaScript component source must use the ESM .js, .mjs, .ts, or .mts dialect"
                .into(),
        ),
    }
}

fn source_limit(family: LiveBridgeFamily) -> usize {
    match family {
        LiveBridgeFamily::C => MAX_C_SOURCE_BYTES,
        _ => MAX_SCRIPT_SOURCE_BYTES,
    }
}

fn c_source_path(decl: &BridgeDecl) -> Result<Option<String>, String> {
    let Some(raw) = decl.from.as_deref() else {
        return Ok(None);
    };
    if Path::new(raw).extension().and_then(|value| value.to_str()) != Some("c") {
        return Err("BridgeSourceError: C source bridge must declare a .c file".into());
    }
    Ok(Some(raw.to_string()))
}

#[derive(Debug, Eq, PartialEq)]
enum CSourceDirective {
    Trivia,
    Other,
    PragmaOnce,
    QuotedInclude(String),
    Define(String),
    Undef(String),
    Ifndef(String),
    Endif,
}

fn snapshot_c_source(root: &Path, raw: &str) -> Result<BridgeSourceSnapshot, String> {
    let primary = snapshot_bridge_file(root, raw, "c-source", MAX_C_SOURCE_BYTES)?;
    let mut stack = Vec::new();
    let mut pragma_once = BTreeSet::new();
    let mut defined_macros = BTreeSet::new();
    let mut include_count = 0;
    let mut total_bytes = 0;
    let bytes = expand_c_source(
        root,
        &primary,
        &mut stack,
        &mut pragma_once,
        &mut defined_macros,
        &mut include_count,
        &mut total_bytes,
    )?;
    Ok(BridgeSourceSnapshot::new(
        primary.logical_path,
        "c-source",
        bytes,
    ))
}

fn expand_c_source(
    root: &Path,
    source: &BridgeSourceSnapshot,
    stack: &mut Vec<String>,
    pragma_once: &mut BTreeSet<String>,
    defined_macros: &mut BTreeSet<String>,
    include_count: &mut usize,
    total_bytes: &mut usize,
) -> Result<Vec<u8>, String> {
    let text = source.text()?;
    let mut probe_comment = false;
    let has_pragma_once = text.split_inclusive('\n').try_fold(false, |found, line| {
        c_source_directive(line, &mut probe_comment)
            .map(|directive| found || directive == CSourceDirective::PragmaOnce)
    })?;
    if probe_comment {
        return Err("BridgeSourceError: unterminated C block comment".into());
    }
    if has_pragma_once && !pragma_once.insert(source.logical_path.clone()) {
        return Ok(Vec::new());
    }
    let guard = conventional_include_guard(text)?;
    if let Some(guard) = &guard {
        if defined_macros.contains(guard) {
            return Ok(Vec::new());
        }
    }
    if stack.len() >= MAX_C_INCLUDE_DEPTH || stack.contains(&source.logical_path) {
        return Err(format!(
            "BridgeSourceError: C include cycle or depth limit at {}",
            source.logical_path
        ));
    }
    *total_bytes = total_bytes
        .checked_add(source.bytes.len())
        .ok_or_else(|| "BridgeResourceError: C source closure size overflow".to_string())?;
    if *total_bytes > MAX_C_CLOSURE_BYTES {
        return Err(format!(
            "BridgeResourceError: C source closure exceeds {MAX_C_CLOSURE_BYTES} bytes"
        ));
    }
    stack.push(source.logical_path.clone());
    let mut output = Vec::with_capacity(source.bytes.len());
    let mut block_comment = false;
    for line in text.split_inclusive('\n') {
        match c_source_directive(line, &mut block_comment)? {
            CSourceDirective::Trivia | CSourceDirective::Other => {
                output.extend_from_slice(line.as_bytes())
            }
            CSourceDirective::PragmaOnce => output.extend_from_slice(b"/* sema: pragma once */\n"),
            CSourceDirective::Define(name) => {
                if guard.as_deref() == Some(name.as_str()) {
                    defined_macros.insert(name);
                }
                output.extend_from_slice(line.as_bytes());
            }
            CSourceDirective::Undef(name) => {
                defined_macros.remove(&name);
                output.extend_from_slice(line.as_bytes());
            }
            CSourceDirective::Ifndef(name) => {
                if guard.as_deref() != Some(name.as_str()) {
                    stack.pop();
                    return Err(
                        "BridgeSourceError: only conventional whole-file C include guards are supported"
                            .into(),
                    );
                }
                output.extend_from_slice(line.as_bytes());
            }
            CSourceDirective::Endif => {
                if guard.is_none() {
                    stack.pop();
                    return Err(
                        "BridgeSourceError: only conventional whole-file C include guards are supported"
                            .into(),
                    );
                }
                output.extend_from_slice(line.as_bytes());
            }
            CSourceDirective::QuotedInclude(relative) => {
                *include_count += 1;
                if *include_count > MAX_C_INCLUDES {
                    stack.pop();
                    return Err(format!(
                        "BridgeResourceError: C source closure exceeds {MAX_C_INCLUDES} includes"
                    ));
                }
                let (relative, _) = normalized_bridge_path(&relative)?;
                let parent = Path::new(&source.logical_path)
                    .parent()
                    .unwrap_or_else(|| Path::new(""));
                let logical = parent.join(relative);
                let logical = logical.to_str().ok_or_else(|| {
                    "BridgePathError: C include path is not valid UTF-8".to_string()
                })?;
                let dependency =
                    snapshot_bridge_file(root, logical, "c-header", MAX_C_SOURCE_BYTES)?;
                output.extend_from_slice(
                    format!(
                        "/* sema: begin {} sha256={} */\n",
                        dependency.logical_path, dependency.sha256
                    )
                    .as_bytes(),
                );
                output.extend_from_slice(&expand_c_source(
                    root,
                    &dependency,
                    stack,
                    pragma_once,
                    defined_macros,
                    include_count,
                    total_bytes,
                )?);
                output.extend_from_slice(b"\n/* sema: end include */\n");
            }
        }
    }
    if block_comment {
        stack.pop();
        return Err("BridgeSourceError: unterminated C block comment".into());
    }
    stack.pop();
    Ok(output)
}

fn c_source_directive(line: &str, block_comment: &mut bool) -> Result<CSourceDirective, String> {
    let logical_line = line.strip_suffix('\n').unwrap_or(line);
    let logical_line = logical_line.strip_suffix('\r').unwrap_or(logical_line);
    if logical_line.ends_with('\\') {
        return Err("BridgeSourceError: C backslash-newline directives are not supported".into());
    }
    let bytes = line.as_bytes();
    let mut visible = Vec::with_capacity(bytes.len());
    let mut code = Vec::with_capacity(bytes.len());
    let mut quote = None;
    let mut index = 0;
    while index < bytes.len() {
        if *block_comment {
            if bytes[index..].starts_with(b"*/") {
                *block_comment = false;
                index += 2;
            } else {
                index += 1;
            }
        } else if let Some(delimiter) = quote {
            visible.push(bytes[index]);
            code.push(b' ');
            if bytes[index] == b'\\' {
                if index + 1 < bytes.len() {
                    visible.push(bytes[index + 1]);
                    code.push(b' ');
                    index += 2;
                } else {
                    index += 1;
                }
            } else {
                if bytes[index] == delimiter {
                    quote = None;
                }
                index += 1;
            }
        } else if bytes[index..].starts_with(b"/*") {
            *block_comment = true;
            visible.push(b' ');
            code.push(b' ');
            index += 2;
        } else if bytes[index..].starts_with(b"//") {
            break;
        } else {
            visible.push(bytes[index]);
            if matches!(bytes[index], b'\'' | b'"') {
                quote = Some(bytes[index]);
                code.push(b' ');
            } else {
                code.push(bytes[index]);
            }
            index += 1;
        }
    }
    if quote.is_some() {
        return Err("BridgeSourceError: unterminated C string or character literal".into());
    }
    let code = String::from_utf8_lossy(&code);
    if code.contains("##") || code.contains("%:%:") {
        return Err("BridgeSourceError: C preprocessor token pasting is not supported".into());
    }
    if code.contains("??") || code.contains('\\') {
        return Err(
            "BridgeSourceError: C trigraphs and universal character names are not supported".into(),
        );
    }
    if c_identifier_present(&code, "_Pragma") || c_identifier_present(&code, "__pragma") {
        return Err("BridgeSourceError: computed C pragmas are not supported".into());
    }
    if ["__has_include", "__has_include_next", "__has_embed"]
        .iter()
        .any(|name| c_identifier_present(&code, name))
    {
        return Err("BridgeSourceError: C external-file probes are not supported".into());
    }
    if ["asm", "__asm", "__asm__"]
        .iter()
        .any(|name| c_identifier_present(&code, name))
    {
        return Err("BridgeSourceError: inline C assembly is not supported".into());
    }
    let visible = String::from_utf8_lossy(&visible);
    let trimmed = visible.trim();
    if trimmed.is_empty() {
        return Ok(CSourceDirective::Trivia);
    }
    if trimmed.starts_with("%:") || trimmed.starts_with("??=") {
        return Err("BridgeSourceError: C digraph/trigraph directives are not supported".into());
    }
    let Some(directive) = trimmed.strip_prefix('#') else {
        return Ok(CSourceDirective::Other);
    };
    let directive = directive.trim_start();
    let name_len = directive
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        .count();
    let (name, argument) = directive.split_at(name_len);
    if name == "pragma" {
        return if argument.trim() == "once" {
            Ok(CSourceDirective::PragmaOnce)
        } else {
            Err(
                "BridgeSourceError: only `#pragma once` is supported in snapshotted C source"
                    .into(),
            )
        };
    }
    if matches!(name, "embed" | "import" | "include_next") {
        return Err("BridgeSourceError: external-reading C directives are not supported".into());
    }
    if name != "include" {
        let argument = argument.trim();
        if matches!(
            name,
            "if" | "ifdef" | "elif" | "elifdef" | "elifndef" | "else"
        ) {
            return Err(
                "BridgeSourceError: conditional C preprocessing outside conventional include guards is not supported"
                    .into(),
            );
        }
        if name == "ifndef" {
            return single_c_macro(argument)
                .map(CSourceDirective::Ifndef)
                .ok_or_else(|| "BridgeSourceError: #ifndef requires one plain macro name".into());
        }
        if name == "define" {
            return Ok(single_c_macro(argument)
                .map(CSourceDirective::Define)
                .unwrap_or(CSourceDirective::Other));
        }
        if name == "undef" {
            return single_c_macro(argument)
                .map(CSourceDirective::Undef)
                .ok_or_else(|| "BridgeSourceError: #undef requires one plain macro name".into());
        }
        if name == "endif" {
            return if argument.is_empty() {
                Ok(CSourceDirective::Endif)
            } else {
                Err("BridgeSourceError: unexpected tokens after #endif".into())
            };
        }
        if matches!(name, "" | "error" | "line" | "warning") {
            return Ok(CSourceDirective::Other);
        }
        return Err(format!(
            "BridgeSourceError: unsupported C preprocessor directive #{name}"
        ));
    }
    let argument = argument.trim();
    if let Some(quoted) = argument.strip_prefix('"') {
        let Some(end) = quoted.find('"') else {
            return Err("BridgeSourceError: unterminated quoted C include".into());
        };
        if !quoted[end + 1..].trim().is_empty() {
            return Err("BridgeSourceError: unexpected tokens after quoted C include".into());
        }
        return Ok(CSourceDirective::QuotedInclude(quoted[..end].to_string()));
    }
    if let Some(system) = argument.strip_prefix('<') {
        let Some(end) = system.find('>') else {
            return Err("BridgeSourceError: unterminated system C include".into());
        };
        let path = &system[..end];
        if !system[end + 1..].trim().is_empty() {
            return Err("BridgeSourceError: unexpected tokens after system C include".into());
        }
        if path.is_empty() {
            return Err("BridgePathError: system C include path must not be empty".into());
        }
        if path.starts_with(['/', '\\'])
            || path.contains(':')
            || Path::new(path)
                .components()
                .any(|component| component == Component::ParentDir)
        {
            return Err("BridgePathError: absolute or parent system C include is forbidden".into());
        }
        return Ok(CSourceDirective::Other);
    }
    Err("BridgeSourceError: macro-computed C includes are not supported".into())
}

fn c_identifier_present(code: &str, needle: &str) -> bool {
    code.split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .any(|token| token == needle)
}

fn single_c_macro(argument: &str) -> Option<String> {
    let mut parts = argument.split_whitespace();
    let name = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let mut bytes = name.bytes();
    let first = bytes.next()?;
    (first.is_ascii_alphabetic() || first == b'_')
        .then_some(())
        .filter(|_| bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
        .map(|_| name.to_string())
}

fn conventional_include_guard(source: &str) -> Result<Option<String>, String> {
    let mut block_comment = false;
    let mut significant = Vec::new();
    for line in source.split_inclusive('\n') {
        let directive = c_source_directive(line, &mut block_comment)?;
        if directive != CSourceDirective::Trivia {
            significant.push(directive);
        }
    }
    if block_comment {
        return Err("BridgeSourceError: unterminated C block comment".into());
    }
    let Some(CSourceDirective::Ifndef(guard)) = significant.first() else {
        if significant.iter().any(|directive| {
            matches!(
                directive,
                CSourceDirective::Ifndef(_) | CSourceDirective::Endif
            )
        }) {
            return Err(
                "BridgeSourceError: only conventional whole-file C include guards are supported"
                    .into(),
            );
        }
        return Ok(None);
    };
    let valid = matches!(
        significant.get(1),
        Some(CSourceDirective::Define(name)) if name == guard
    ) && matches!(significant.last(), Some(CSourceDirective::Endif))
        && significant
            .iter()
            .filter(|directive| matches!(directive, CSourceDirective::Ifndef(_)))
            .count()
            == 1
        && significant
            .iter()
            .filter(|directive| matches!(directive, CSourceDirective::Endif))
            .count()
            == 1
        && !significant
            .iter()
            .any(|directive| matches!(directive, CSourceDirective::Undef(name) if name == guard));
    if !valid {
        return Err(
            "BridgeSourceError: malformed or ambiguous conventional C include guard".into(),
        );
    }
    Ok(Some(guard.clone()))
}

fn link_directive(decl: &BridgeDecl) -> Result<Option<(String, Option<String>)>, String> {
    let mut found = None;
    for statement in &decl.items {
        let StmtKind::Directive {
            name,
            args,
            kwargs,
            body,
        } = &statement.kind
        else {
            continue;
        };
        if name != &Directive::Link {
            continue;
        }
        if found.is_some() {
            return Err("BridgeSourceError: C bridge may declare only one `link`".into());
        }
        if body.is_some() || args.len() != 1 {
            return Err("BridgeSourceError: `link` requires exactly one string path".into());
        }
        let sema_core::ast::ExprKind::Lit(sema_core::ast::Lit::Str(path)) = &args[0].kind else {
            return Err("BridgeSourceError: `link` requires exactly one string path".into());
        };
        let mut digest = None;
        for (name, value) in kwargs {
            if name != "sha256" {
                return Err(format!(
                    "BridgeSourceError: unsupported `link` argument {name:?}"
                ));
            }
            if digest.is_some() {
                return Err("BridgeSourceError: `link` may declare sha256 only once".into());
            }
            let sema_core::ast::ExprKind::Lit(sema_core::ast::Lit::Str(value)) = &value.kind else {
                return Err("BridgeSourceError: `link` sha256 must be a string literal".into());
            };
            digest = Some(value.clone());
        }
        found = Some((path.clone(), digest));
    }
    Ok(found)
}

fn validate_symbol_directives(decl: &BridgeDecl, family: LiveBridgeFamily) -> Result<(), String> {
    fn validate_body(
        body: &[sema_core::ast::Stmt],
        family: LiveBridgeFamily,
    ) -> Result<(), String> {
        for statement in body {
            let StmtKind::Def(definition) = &statement.kind else {
                continue;
            };
            let symbols = definition
                .body
                .iter()
                .filter_map(|statement| match &statement.kind {
                    StmtKind::Directive {
                        name,
                        args,
                        kwargs,
                        body,
                    } if name == &Directive::Symbol => Some((args, kwargs, body)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            if symbols.is_empty() {
                continue;
            }
            if family != LiveBridgeFamily::C {
                return Err("BridgeSourceError: `symbol` is supported only by c.abi".into());
            }
            if symbols.len() != 1 {
                return Err(format!(
                    "BridgeSourceError: bridge export {} may declare only one `symbol`",
                    definition.name
                ));
            }
            let (args, kwargs, nested) = symbols[0];
            if nested.is_some() || !kwargs.is_empty() || args.len() != 1 {
                return Err(
                    "BridgeSourceError: `symbol` requires exactly one string argument".into(),
                );
            }
            let sema_core::ast::ExprKind::Lit(sema_core::ast::Lit::Str(symbol)) = &args[0].kind
            else {
                return Err(
                    "BridgeSourceError: `symbol` requires exactly one string argument".into(),
                );
            };
            crate::cabi::validate_c_symbol(symbol)
                .map_err(|error| format!("BridgeSourceError: {error}"))?;
        }
        Ok(())
    }

    validate_body(&decl.items, family)?;
    for statement in &decl.items {
        if let StmtKind::Directive {
            name,
            body: Some(body),
            ..
        } = &statement.kind
        {
            if name == &Directive::Expose {
                validate_body(body, family)?;
            }
        }
    }
    Ok(())
}

fn validate_sha256(want: &str, got: &str) -> Result<(), String> {
    let want = want.trim().trim_start_matches("sha256:");
    if want.len() != 64 || !want.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("BridgeSourceError: sha256 must contain exactly 64 hex digits".into());
    }
    if want.eq_ignore_ascii_case(got) {
        Ok(())
    } else {
        Err(format!(
            "BridgeSourceError: sha256 mismatch: expected {want}, got {got}"
        ))
    }
}

fn normalized_bridge_path(raw: &str) -> Result<(PathBuf, String), String> {
    if raw.is_empty()
        || raw.len() > MAX_BRIDGE_PATH_BYTES
        || raw.contains(['\\', ':', '\0'])
        || Path::new(raw).is_absolute()
    {
        return Err("BridgePathError: source path must be a bounded project-relative path".into());
    }
    let mut relative = PathBuf::new();
    let mut logical = Vec::new();
    for component in Path::new(raw).components() {
        let Component::Normal(component) = component else {
            return Err("BridgePathError: source path may contain only normal components".into());
        };
        let component = component
            .to_str()
            .ok_or_else(|| "BridgePathError: source path is not valid UTF-8".to_string())?;
        relative.push(component);
        logical.push(component);
    }
    if logical.is_empty() {
        return Err("BridgePathError: source path must not be empty".into());
    }
    Ok((relative, logical.join("/")))
}

#[cfg(unix)]
pub(crate) fn snapshot_bridge_file(
    root: &Path,
    raw: &str,
    kind: &'static str,
    max_bytes: usize,
) -> Result<BridgeSourceSnapshot, String> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let (relative, logical) = normalized_bridge_path(raw)?;
    let root_name = CString::new(root.as_os_str().as_bytes())
        .map_err(|_| "BridgePathError: project root contains NUL".to_string())?;
    // SAFETY: `root_name` is NUL-terminated; a successful descriptor is
    // transferred immediately to `File`. Opening the root itself with
    // `O_NOFOLLOW` removes the canonicalize-then-open replacement race.
    let root_fd = unsafe {
        libc::open(
            root_name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if root_fd < 0 {
        return Err(format!(
            "BridgePathError: open project root: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `open` returned a new owned descriptor.
    let mut parent = unsafe { std::fs::File::from_raw_fd(root_fd) };
    let components = relative.components().collect::<Vec<_>>();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(component) = component else {
            unreachable!("path was normalized")
        };
        let name = CString::new(component.as_encoded_bytes())
            .map_err(|_| "BridgePathError: source component contains NUL".to_string())?;
        let final_component = index + 1 == components.len();
        let flags = if final_component {
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC
        } else {
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC
        };
        // SAFETY: `parent` owns a live directory fd, `name` is NUL-terminated,
        // and a successful returned fd is immediately transferred to `File`.
        let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return Err(format!(
                "BridgePathError: open confined source {logical:?}: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: `openat` returned a new owned descriptor.
        let opened = unsafe { std::fs::File::from_raw_fd(fd) };
        let metadata = opened
            .metadata()
            .map_err(|error| format!("BridgePathError: inspect source {logical:?}: {error}"))?;
        if final_component {
            if !metadata.is_file() {
                return Err(format!(
                    "BridgePathError: source {logical:?} is not a regular file"
                ));
            }
            if metadata.len() > max_bytes as u64 {
                return Err(source_limit_error(&logical, max_bytes));
            }
            let mut bytes = Vec::with_capacity(metadata.len() as usize);
            opened
                .take(max_bytes as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| format!("BridgeSourceError: read source {logical:?}: {error}"))?;
            if bytes.len() > max_bytes {
                return Err(source_limit_error(&logical, max_bytes));
            }
            return Ok(BridgeSourceSnapshot::new(logical, kind, bytes));
        }
        if !metadata.is_dir() {
            return Err(format!(
                "BridgePathError: source parent component is not a directory: {logical:?}"
            ));
        }
        parent = opened;
    }
    unreachable!("normalized paths contain a component")
}

#[cfg(not(unix))]
pub(crate) fn snapshot_bridge_file(
    _root: &Path,
    _raw: &str,
    _kind: &'static str,
    _max_bytes: usize,
) -> Result<BridgeSourceSnapshot, String> {
    Err(
        "BridgeUnavailable: confined file-backed bridges are not implemented on this platform"
            .into(),
    )
}

fn source_limit_error(path: &str, max_bytes: usize) -> String {
    format!("BridgeResourceError: source {path:?} exceeds the {max_bytes}-byte limit")
}

pub(crate) fn percent_encode_resource(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(b"0123456789ABCDEF"[(byte >> 4) as usize]));
            encoded.push(char::from(b"0123456789ABCDEF"[(byte & 0x0f) as usize]));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixture root for one test, unique across concurrent `cargo test` runs.
    ///
    /// `temp_dir()` is shared by every process on the machine and this helper
    /// opens with `remove_dir_all`, so without the process id one run wipes a
    /// concurrent run's live fixture. `tag` is the per-test discriminator and
    /// must stay distinct across this module's tests.
    fn root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("bridge-source-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("foreign")).unwrap();
        root
    }

    #[test]
    fn confined_snapshot_is_bounded_content_addressed_and_immutable() {
        let root = root("stable");
        let path = root.join("foreign/code.py");
        std::fs::write(&path, "value = 1\n").unwrap();
        let snapshot = snapshot_bridge_file(&root, "foreign/code.py", "python", 10).unwrap();
        std::fs::write(path, "value = 2\n").unwrap();
        assert_eq!(snapshot.text().unwrap(), "value = 1\n");
        assert_eq!(snapshot.sha256.len(), 64);
        assert!(snapshot_bridge_file(&root, "foreign/code.py", "python", 9).is_err());
    }

    #[test]
    fn path_grammar_and_nonregular_sources_fail_closed() {
        let root = root("paths");
        for raw in [
            "",
            "/tmp/outside.py",
            "../outside.py",
            "foreign\\code.py",
            "C:code.py",
        ] {
            assert!(
                snapshot_bridge_file(&root, raw, "python", 1024).is_err(),
                "{raw}"
            );
        }
        assert!(snapshot_bridge_file(&root, "foreign", "python", 1024).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("code.py", root.join("foreign/link.py")).unwrap();
            assert!(snapshot_bridge_file(&root, "foreign/link.py", "python", 1024).is_err());
            let outside = root.with_extension("outside");
            std::fs::create_dir_all(&outside).unwrap();
            std::fs::write(outside.join("code.py"), "value = 1\n").unwrap();
            std::os::unix::fs::symlink(&outside, root.join("foreign/linked")).unwrap();
            assert!(snapshot_bridge_file(&root, "foreign/linked/code.py", "python", 1024).is_err());
            let root_link = root.with_extension("root-link");
            let _ = std::fs::remove_file(&root_link);
            std::os::unix::fs::symlink(&root, &root_link).unwrap();
            assert!(snapshot_bridge_file(&root_link, "foreign/code.py", "python", 1024).is_err());
            std::fs::remove_file(root_link).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn fifo_and_invalid_utf8_fail_without_blocking_or_execution() {
        use std::os::unix::ffi::OsStrExt;

        let root = root("special");
        let fifo = root.join("foreign/source.py");
        let fifo_name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: the path is NUL-free and points inside this private test root.
        assert_eq!(unsafe { libc::mkfifo(fifo_name.as_ptr(), 0o600) }, 0);
        assert!(snapshot_bridge_file(&root, "foreign/source.py", "python", 1024).is_err());
        std::fs::remove_file(fifo).unwrap();
        std::fs::write(root.join("foreign/source.py"), [0xff]).unwrap();
        let snapshot = snapshot_bridge_file(&root, "foreign/source.py", "python", 1024).unwrap();
        assert!(snapshot.text().is_err());
    }

    #[test]
    fn resource_encoding_is_unambiguous() {
        assert_eq!(percent_encode_resource("a:b/c%= z"), "a%3Ab%2Fc%25%3D%20z");
    }

    #[test]
    fn javascript_dependencies_fail_at_snapshot_validation_without_string_false_positives() {
        for source in [
            "import 'file:///tmp/dependency.mjs';",
            "const load = () => import('.' + '/dependency.mjs');",
            "const load = () => import('\\u002e/dependency.mjs');",
            "export { value } from './dependency.mjs';",
            "export * from './dependency.mjs';",
            "const value = `${import('./dependency.mjs')}`;",
        ] {
            let snapshot = BridgeSourceSnapshot::new(
                "foreign/main.mjs".into(),
                "javascript",
                source.as_bytes().to_vec(),
            );
            assert!(
                validate_script_source(LiveBridgeFamily::JavaScript, &snapshot).is_err(),
                "dependency syntax was admitted: {source}"
            );
        }
        let source = "const path = './not-an-import'; // import('./commented')\nexport function value() { return path; }";
        let snapshot = BridgeSourceSnapshot::new(
            "foreign/main.mjs".into(),
            "javascript",
            source.as_bytes().to_vec(),
        );
        validate_script_source(LiveBridgeFamily::JavaScript, &snapshot).unwrap();
    }

    #[test]
    fn javascript_extensions_select_a_stable_dialect() {
        for extension in ["ts", "mts"] {
            assert_eq!(
                file_source_kind(
                    LiveBridgeFamily::JavaScript,
                    &format!("foreign/main.{extension}")
                )
                .unwrap(),
                "typescript"
            );
        }
        for extension in ["cjs", "cts"] {
            assert!(file_source_kind(
                LiveBridgeFamily::JavaScript,
                &format!("foreign/main.{extension}")
            )
            .is_err());
        }
        assert!(file_source_kind(LiveBridgeFamily::JavaScript, "foreign/main.txt").is_err());
    }

    #[test]
    fn c_snapshot_binds_project_headers_and_rejects_external_includes() {
        let root = root("c-closure");
        std::fs::write(
            root.join("foreign/kernel.c"),
            "#include \"kernel.h\"\ndouble value(double n) { return n + VALUE; }\n",
        )
        .unwrap();
        let header = root.join("foreign/kernel.h");
        std::fs::write(&header, "#define VALUE 1.0\n").unwrap();
        let first = snapshot_c_source(&root, "foreign/kernel.c").unwrap();
        std::fs::write(&header, "#define VALUE 2.0\n").unwrap();
        let second = snapshot_c_source(&root, "foreign/kernel.c").unwrap();
        assert!(first.text().unwrap().contains("#define VALUE 1.0"));
        assert!(second.text().unwrap().contains("#define VALUE 2.0"));
        assert_ne!(first.sha256, second.sha256);

        std::fs::write(root.join("foreign/kernel.c"), "#include \"/etc/passwd\"\n").unwrap();
        assert!(snapshot_c_source(&root, "foreign/kernel.c").is_err());
    }

    #[test]
    fn c_scanner_distinguishes_literals_from_comments_and_rejects_external_readers() {
        let root = root("c-lexer");
        let source = root.join("foreign/kernel.c");
        std::fs::write(
            &source,
            "const char *text = \"/* // */\";\nchar slash = '/';\ndouble value(double n) { return n; }\n",
        )
        .unwrap();
        snapshot_c_source(&root, "foreign/kernel.c").unwrap();

        for adversarial in [
            "const char *text = \"/*\";\n#include \"/tmp/evil.h\"\n",
            "const char *text = \"//\";\n#include \"../evil.h\"\n",
            "#embed \"payload.bin\"\n",
            "_Pragma(\"GCC dependency \\\"/tmp/evil\\\"\")\n",
            "#define CAT(a,b) a##b\nCAT(_Pra,gma)(\"GCC dependency /tmp/evil\")\n",
            "#if __has_include(\"/tmp/evil.h\")\n#endif\n",
            "#if __has_embed(\"/tmp/evil.bin\")\n#endif\n",
            "__asm__(\".incbin /tmp/evil.bin\");\n",
        ] {
            std::fs::write(&source, adversarial).unwrap();
            assert!(
                snapshot_c_source(&root, "foreign/kernel.c").is_err(),
                "external reader was admitted: {adversarial}"
            );
        }
    }

    #[test]
    fn conventional_c_include_guards_break_cycles_but_unguarded_cycles_fail() {
        let root = root("c-guards");
        std::fs::write(
            root.join("foreign/kernel.c"),
            "#include \"a.h\"\ndouble value(double n) { return n; }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("foreign/a.h"),
            "#ifndef A_H\n#define A_H\n#include \"b.h\"\n#endif\n",
        )
        .unwrap();
        std::fs::write(
            root.join("foreign/b.h"),
            "#ifndef B_H\n#define B_H\n#include \"a.h\"\n#endif\n",
        )
        .unwrap();
        snapshot_c_source(&root, "foreign/kernel.c").unwrap();

        std::fs::write(root.join("foreign/a.h"), "#include \"b.h\"\n").unwrap();
        std::fs::write(root.join("foreign/b.h"), "#include \"a.h\"\n").unwrap();
        assert!(snapshot_c_source(&root, "foreign/kernel.c").is_err());
    }

    #[test]
    fn c_include_guards_accept_comment_banners_and_spaced_directives() {
        let root = root("c-spaced-guards");
        std::fs::write(
            root.join("foreign/kernel.c"),
            "# include \"a.h\"\ndouble value(double n) { return n; }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("foreign/a.h"),
            "/* license\n * banner\n */\n# ifndef A_H\n# define A_H\n# include \"b.h\"\n# endif /* A_H */\n",
        )
        .unwrap();
        std::fs::write(
            root.join("foreign/b.h"),
            "// banner\n# ifndef B_H\n# define B_H\n# include \"a.h\"\n# endif\n",
        )
        .unwrap();
        snapshot_c_source(&root, "foreign/kernel.c").unwrap();
    }

    #[test]
    fn c_undef_reinclude_matches_reference_preprocessor() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let root = root("c-undef-reinclude");
        std::fs::write(
            root.join("foreign/kernel.c"),
            "#include \"guarded.h\"\n#undef GUARDED_H\n#include \"guarded.h\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("foreign/guarded.h"),
            "#ifndef GUARDED_H\n#define GUARDED_H\nstatic int sema_marker = 7;\n#endif\n",
        )
        .unwrap();
        let snapshot = snapshot_c_source(&root, "foreign/kernel.c").unwrap();
        assert_eq!(snapshot.text().unwrap().matches("sema_marker").count(), 2);

        let Ok(reference) = Command::new("cc")
            .arg("-E")
            .arg("-P")
            .arg("-x")
            .arg("c")
            .arg(root.join("foreign/kernel.c"))
            .stdout(Stdio::piped())
            .spawn()
        else {
            return;
        };
        let reference = reference.wait_with_output().unwrap();
        assert!(reference.status.success());

        let mut expanded = Command::new("cc")
            .arg("-E")
            .arg("-P")
            .arg("-x")
            .arg("c")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        expanded
            .stdin
            .take()
            .unwrap()
            .write_all(snapshot.text().unwrap().as_bytes())
            .unwrap();
        let expanded = expanded.wait_with_output().unwrap();
        assert!(expanded.status.success());
        let reference = String::from_utf8(reference.stdout).unwrap();
        let expanded = String::from_utf8(expanded.stdout).unwrap();
        assert_eq!(
            expanded
                .lines()
                .filter(|line| !line.trim().is_empty())
                .collect::<Vec<_>>(),
            reference
                .lines()
                .filter(|line| !line.trim().is_empty())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn javascript_dependency_scanner_accepts_members_properties_regex_and_local_exports() {
        for source in [
            "const obj={import(){return 1}}; export function value(){ return obj.import(); }",
            "export function value(){ return ({ import: 1 }).import; }",
            "export function value(){ return /import/.test('import') ? 1 : 0; }",
            "export function value(){ let x=4; return x++ / 2; }",
            "export function value(){ let x=4; return x-- / 2; }",
            "interface Box { import: number }\nconst box: Box={import:1}; export { box }; export function value(){return box.import;}",
            "const value=1; export { value };",
        ] {
            validate_javascript_dependencies(source).unwrap();
        }
    }

    #[test]
    fn javascript_dependency_scanner_rejects_imports_and_export_from_with_comments() {
        for source in [
            "import 'dep';",
            "import value from 'dep';",
            "import { value } from 'dep';",
            "import type { Value } from 'dep';",
            "import Value = require('dep');",
            "import/* comment */('dep');",
            "const seed=1; import('./external.mjs');",
            "let x=1,y=2; x++ / import('dep').catch(() => 0) / y;",
            "let x=1,y=2; x-- / import('dep').catch(() => 0) / y;",
            "{ import('./external.mjs') }",
            "export * from 'dep';",
            "export { value } from 'dep';",
            "export type { Value } from 'dep';",
            "export/* comment */{value}/* comment */from 'dep';",
        ] {
            assert!(
                validate_javascript_dependencies(source).is_err(),
                "dependency syntax was admitted: {source}"
            );
        }
    }
}
