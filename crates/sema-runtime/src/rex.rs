//! Tiny std-only regex subset for `re"..."` match patterns. Supported:
//! anchors ^ $, literals, `.`, escapes \d \w \s \. etc., character classes
//! `[A-Z0-9 .-]` (ranges + literals, leading ^ negation), quantifiers
//! + * ? {n} {n,m} (greedy, backtracking), and named groups `(?P<name>...)`
//! with an optional conversion suffix `(?P<name:int>...)`.

#[derive(Debug, Clone)]
enum Node {
    Lit(char),
    Any,
    Class {
        items: Vec<ClassItem>,
        neg: bool,
    },
    Group {
        name: Option<(String, Conv)>,
        name_span: Option<(usize, usize)>,
        nodes: Vec<Node>,
    },
    Repeat {
        node: Box<Node>,
        min: usize,
        max: usize,
    },
}

#[derive(Debug, Clone)]
enum ClassItem {
    Ch(char),
    Range(char, char),
    Digit,
    Word,
    Space,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Conv {
    Str,
    Int,
}

pub struct Regex {
    nodes: Vec<Node>,
    anchored_start: bool,
    anchored_end: bool,
}

#[derive(Debug, Clone)]
pub struct Capture {
    pub name: String,
    pub conv: Conv,
    pub text: String,
}

pub fn compile(pattern: &str) -> Result<Regex, String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    let anchored_start = chars.first() == Some(&'^');
    if anchored_start {
        i = 1;
    }
    let mut end = chars.len();
    let anchored_end = chars.last() == Some(&'$') && !ends_with_escape(&chars);
    if anchored_end {
        end -= 1;
    }
    let (nodes, ni) = parse_seq(&chars[..end], i, None)?;
    if ni != end {
        return Err(format!("unexpected ')' at {ni}"));
    }
    Ok(Regex {
        nodes,
        anchored_start,
        anchored_end,
    })
}

impl Regex {
    pub fn capture_types(&self) -> Vec<(String, Conv)> {
        fn collect(nodes: &[Node], captures: &mut Vec<(String, Conv)>) {
            for node in nodes {
                match node {
                    Node::Group {
                        name: Some((name, conversion)),
                        nodes,
                        ..
                    } => {
                        captures.push((name.clone(), *conversion));
                        collect(nodes, captures);
                    }
                    Node::Group { nodes, .. } => collect(nodes, captures),
                    Node::Repeat { node, .. } => {
                        collect(std::slice::from_ref(node.as_ref()), captures)
                    }
                    Node::Lit(_) | Node::Any | Node::Class { .. } => {}
                }
            }
        }

        let mut captures = Vec::new();
        collect(&self.nodes, &mut captures);
        captures
    }

    pub(crate) fn capture_spans(&self) -> Vec<(String, usize, usize)> {
        fn collect(nodes: &[Node], out: &mut Vec<(String, usize, usize)>) {
            for node in nodes {
                match node {
                    Node::Group {
                        name: Some((name, _)),
                        name_span: Some((start, end)),
                        nodes,
                    } => {
                        out.push((name.clone(), *start, *end));
                        collect(nodes, out);
                    }
                    Node::Group { nodes, .. } => collect(nodes, out),
                    Node::Repeat { node, .. } => collect(std::slice::from_ref(node.as_ref()), out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        collect(&self.nodes, &mut out);
        out
    }
}

fn ends_with_escape(chars: &[char]) -> bool {
    chars.len() >= 2 && chars[chars.len() - 2] == '\\'
}

fn parse_seq(
    chars: &[char],
    mut i: usize,
    until: Option<char>,
) -> Result<(Vec<Node>, usize), String> {
    let mut nodes = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if Some(c) == until {
            return Ok((nodes, i));
        }
        let node = match c {
            '(' => {
                let (group, ni) = parse_group(chars, i)?;
                i = ni;
                group
            }
            '[' => {
                let (class, ni) = parse_class(chars, i)?;
                i = ni;
                class
            }
            '.' => {
                i += 1;
                Node::Any
            }
            '\\' => {
                let esc = *chars.get(i + 1).ok_or("dangling escape")?;
                i += 2;
                escape_node(esc)
            }
            _ => {
                i += 1;
                Node::Lit(c)
            }
        };
        // Quantifier suffix.
        let quantified = if i < chars.len() {
            match chars[i] {
                '+' => {
                    i += 1;
                    Node::Repeat {
                        node: Box::new(node),
                        min: 1,
                        max: usize::MAX,
                    }
                }
                '*' => {
                    i += 1;
                    Node::Repeat {
                        node: Box::new(node),
                        min: 0,
                        max: usize::MAX,
                    }
                }
                '?' => {
                    i += 1;
                    Node::Repeat {
                        node: Box::new(node),
                        min: 0,
                        max: 1,
                    }
                }
                '{' => {
                    let close = chars[i..]
                        .iter()
                        .position(|&c| c == '}')
                        .ok_or("unclosed {n}")?
                        + i;
                    let body: String = chars[i + 1..close].iter().collect();
                    i = close + 1;
                    let (min, max) = if let Some((a, b)) = body.split_once(',') {
                        let min = a.trim().parse::<usize>().map_err(|e| e.to_string())?;
                        let max = if b.trim().is_empty() {
                            usize::MAX
                        } else {
                            b.trim().parse::<usize>().map_err(|e| e.to_string())?
                        };
                        (min, max)
                    } else {
                        let n = body.trim().parse::<usize>().map_err(|e| e.to_string())?;
                        (n, n)
                    };
                    Node::Repeat {
                        node: Box::new(node),
                        min,
                        max,
                    }
                }
                _ => node,
            }
        } else {
            node
        };
        nodes.push(quantified);
    }
    if until.is_some() {
        return Err("unclosed group".into());
    }
    Ok((nodes, i))
}

fn parse_group(chars: &[char], i: usize) -> Result<(Node, usize), String> {
    // chars[i] == '('
    let mut j = i + 1;
    let mut name = None;
    let mut name_span = None;
    if chars.get(j) == Some(&'?')
        && chars.get(j + 1) == Some(&'P')
        && chars.get(j + 2) == Some(&'<')
    {
        let close = chars[j..]
            .iter()
            .position(|&c| c == '>')
            .ok_or("unclosed group name")?
            + j;
        let raw: String = chars[j + 3..close].iter().collect();
        let (n, conv) = match raw.split_once(':') {
            Some((n, "int")) => (n.to_string(), Conv::Int),
            Some((n, _)) => (n.to_string(), Conv::Str),
            None => (raw, Conv::Str),
        };
        name_span = Some((j + 3, j + 3 + n.chars().count()));
        name = Some((n, conv));
        j = close + 1;
    }
    let (nodes, nj) = parse_seq(chars, j, Some(')'))?;
    Ok((
        Node::Group {
            name,
            name_span,
            nodes,
        },
        nj + 1,
    ))
}

fn parse_class(chars: &[char], i: usize) -> Result<(Node, usize), String> {
    // chars[i] == '['
    let mut j = i + 1;
    let neg = chars.get(j) == Some(&'^');
    if neg {
        j += 1;
    }
    let mut items = Vec::new();
    let mut first = true;
    while j < chars.len() {
        let c = chars[j];
        if c == ']' && !first {
            return Ok((Node::Class { items, neg }, j + 1));
        }
        first = false;
        if c == '\\' {
            let esc = *chars.get(j + 1).ok_or("dangling escape in class")?;
            items.push(match esc {
                'd' => ClassItem::Digit,
                'w' => ClassItem::Word,
                's' => ClassItem::Space,
                other => ClassItem::Ch(other),
            });
            j += 2;
            continue;
        }
        if chars.get(j + 1) == Some(&'-') && chars.get(j + 2).map_or(false, |&e| e != ']') {
            items.push(ClassItem::Range(c, chars[j + 2]));
            j += 3;
        } else {
            items.push(ClassItem::Ch(c));
            j += 1;
        }
    }
    Err("unclosed character class".into())
}

fn escape_node(c: char) -> Node {
    match c {
        'd' => Node::Class {
            items: vec![ClassItem::Digit],
            neg: false,
        },
        'w' => Node::Class {
            items: vec![ClassItem::Word],
            neg: false,
        },
        's' => Node::Class {
            items: vec![ClassItem::Space],
            neg: false,
        },
        other => Node::Lit(other),
    }
}

fn class_matches(items: &[ClassItem], neg: bool, c: char) -> bool {
    let hit = items.iter().any(|item| match item {
        ClassItem::Ch(x) => *x == c,
        ClassItem::Range(a, b) => *a <= c && c <= *b,
        ClassItem::Digit => c.is_ascii_digit(),
        ClassItem::Word => c.is_alphanumeric() || c == '_',
        ClassItem::Space => c.is_whitespace(),
    });
    hit != neg
}

impl Regex {
    /// Match against the whole/partial string per anchors; returns named
    /// captures on success.
    pub fn find(&self, text: &str) -> Option<Vec<Capture>> {
        let chars: Vec<char> = text.chars().collect();
        let starts: Vec<usize> = if self.anchored_start {
            vec![0]
        } else {
            (0..=chars.len()).collect()
        };
        for start in starts {
            let mut caps = Vec::new();
            let anchored_end = self.anchored_end;
            let n = chars.len();
            let done = m_seq(&self.nodes, &chars, start, &mut caps, &|pos, _| {
                if !anchored_end || pos == n {
                    Some(pos)
                } else {
                    None
                }
            });
            if done.is_some() {
                return Some(caps);
            }
        }
        None
    }
}

/// Continuation-passing backtracking matcher: `cont(pos, caps)` decides
/// whether the remainder of the pattern accepts from `pos`.
type Cont<'a> = dyn Fn(usize, &mut Vec<Capture>) -> Option<usize> + 'a;

fn m_seq(
    nodes: &[Node],
    text: &[char],
    pos: usize,
    caps: &mut Vec<Capture>,
    cont: &Cont,
) -> Option<usize> {
    let Some((first, rest)) = nodes.split_first() else {
        return cont(pos, caps);
    };
    m_node(first, text, pos, caps, &|p, c| {
        m_seq(rest, text, p, c, cont)
    })
}

fn m_node(
    node: &Node,
    text: &[char],
    pos: usize,
    caps: &mut Vec<Capture>,
    cont: &Cont,
) -> Option<usize> {
    match node {
        Node::Lit(c) => {
            if text.get(pos) == Some(c) {
                cont(pos + 1, caps)
            } else {
                None
            }
        }
        Node::Any => {
            if pos < text.len() {
                cont(pos + 1, caps)
            } else {
                None
            }
        }
        Node::Class { items, neg } => {
            if pos < text.len() && class_matches(items, *neg, text[pos]) {
                cont(pos + 1, caps)
            } else {
                None
            }
        }
        Node::Group {
            name, nodes: inner, ..
        } => m_seq(inner, text, pos, caps, &|end, c| {
            let checkpoint = c.len();
            if let Some((n, conv)) = name {
                c.push(Capture {
                    name: n.clone(),
                    conv: *conv,
                    text: text[pos..end].iter().collect(),
                });
            }
            match cont(end, c) {
                Some(done) => Some(done),
                None => {
                    c.truncate(checkpoint);
                    None
                }
            }
        }),
        Node::Repeat { node, min, max } => m_repeat(node, *min, *max, 0, text, pos, caps, cont),
    }
}

#[allow(clippy::too_many_arguments)]
fn m_repeat(
    node: &Node,
    min: usize,
    max: usize,
    done: usize,
    text: &[char],
    pos: usize,
    caps: &mut Vec<Capture>,
    cont: &Cont,
) -> Option<usize> {
    // Greedy: try one more repetition first (guarding zero-width loops),
    // then fall back to stopping here once `min` is satisfied.
    if done < max {
        let checkpoint = caps.len();
        let more = m_node(node, text, pos, caps, &|p, c| {
            if p == pos {
                return None; // zero-width repeat guard
            }
            m_repeat(node, min, max, done + 1, text, p, c, cont)
        });
        if more.is_some() {
            return more;
        }
        caps.truncate(checkpoint);
    }
    if done >= min {
        cont(pos, caps)
    } else {
        None
    }
}
