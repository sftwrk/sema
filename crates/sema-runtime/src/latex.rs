//! Bounded console LaTeX rendering (`latex.render`, `latex.of`).
//!
//! `latex.render(source)` renders a LaTeX math expression to a multi-line
//! Unicode text block via the pinned `txm` 0.1.4 layout engine. The returned
//! string is newline-terminated with one line per rendered row, so the pinned
//! renderer version keeps output bytes reproducible. `latex.of(value)`
//! serializes a Sema value to LaTeX math source: exact integers, canonical
//! rationals (`\frac{p}{q}`), finite floats, complex scalars (`a + b i`),
//! numeric lists/tuples and rank-1/2 tensors (`\begin{pmatrix}…\end{pmatrix}`),
//! and `equation` values, which are lowered through the equation engine with
//! every parameter bound to a symbolic variable and serialized by walking the
//! resulting `Sym` AST (powers `x^{n}`, products, quotients `\frac`, `\sqrt`,
//! and the canonical unary function table `\sin`, `\cos`, …).
//!
//! Composition `latex.render(latex.of(x))` is the pretty-print path: `of`
//! emits only source the pinned renderer's grammar accepts (matrix output uses
//! `pmatrix`, which txm parses natively).
//!
//! Ethos (PRODUCTION-READINESS): no silent fallbacks. Inputs are preflighted
//! against explicit byte ceilings (`ResourceLimit`); parse/render failures
//! surface the renderer's own message as a typed `LatexError`; unsupported
//! `latex.of` values fail a typed `LatexError` naming the kind — never a lossy
//! stringification. Evaluated CAS results exit equation blocks as plain `str`
//! today, so `latex.of` rejects strings with a hint to pass the `equation`
//! value itself; an AST-preserving symbolic exit remains an honest gap in
//! `impl/conformance.json` (`module.latex`).
//!
//! Both operations are deterministic string work: the effect row is pure
//! (`!{}`), nothing is journaled, and no ambient state is read.

use std::rc::Rc;

use num_traits::{One, Signed};
use sema_core::span::Span;
use sema_math::{MathValue, Sym};

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::{TensorData, Value};

/// LaTeX source ceiling for `latex.render` input and `latex.of` output, so the
/// composed pretty-print path is closed under the same bound.
pub(crate) const MAX_SOURCE_BYTES: usize = 4_096;
/// Rendered Unicode-block ceiling for `latex.render` output.
pub(crate) const MAX_OUTPUT_BYTES: usize = 64 * 1024;
/// Symbolic-walk recursion ceiling, matching the equation engine's own
/// expression-depth bound so a valid `Sym` can never overflow the stack here.
const MAX_SYM_DEPTH: usize = 128;

/// A typed serialization failure: the runtime error kind plus its message.
#[derive(Debug)]
struct LatexFail {
    kind: &'static str,
    message: String,
}

impl LatexFail {
    fn latex(message: impl Into<String>) -> LatexFail {
        LatexFail {
            kind: "LatexError",
            message: message.into(),
        }
    }

    fn resource(message: impl Into<String>) -> LatexFail {
        LatexFail {
            kind: "ResourceLimit",
            message: message.into(),
        }
    }
}

impl Interp {
    pub(crate) fn latex_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        if !matches!(op, "render" | "of") {
            return self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'latex.{op}'"),
            );
        }
        if args.len() != 1 || !kwargs.is_empty() {
            return self.err_at(
                ctx,
                span,
                "ShapeError",
                &format!(
                    "latex.{op} expects exactly one positional argument and no keywords, got {} positional and {} keyword argument(s)",
                    args.len(),
                    kwargs.len()
                ),
            );
        }
        let result = match op {
            "render" => {
                let Value::Str(source) = &args[0] else {
                    return self.err_at(ctx, span, "DTypeError", "latex.render source must be str");
                };
                render_source(source)
            }
            _ => value_to_latex(self, &args[0]).and_then(|source| {
                if source.len() > MAX_SOURCE_BYTES {
                    return Err(LatexFail::resource(format!(
                        "latex.of output is {} bytes, exceeding the {MAX_SOURCE_BYTES}-byte LaTeX-source limit",
                        source.len()
                    )));
                }
                Ok(source)
            }),
        };
        match result {
            Ok(text) => Ok(Value::str(text)),
            Err(failure) => self.err_at(ctx, span, failure.kind, &failure.message),
        }
    }
}

/// Render bounded LaTeX source to its multi-line Unicode block via txm.
fn render_source(source: &str) -> Result<String, LatexFail> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(LatexFail::resource(format!(
            "latex.render source is {} bytes, exceeding the {MAX_SOURCE_BYTES}-byte limit",
            source.len()
        )));
    }
    let rendered =
        txm::render(source).map_err(|error| LatexFail::latex(format!("latex.render: {error}")))?;
    if rendered.len() > MAX_OUTPUT_BYTES {
        return Err(LatexFail::resource(format!(
            "latex.render output is {} bytes, exceeding the {MAX_OUTPUT_BYTES}-byte limit",
            rendered.len()
        )));
    }
    Ok(rendered)
}

/// Serialize a runtime value to LaTeX math source, or fail typed naming the
/// unsupported kind. Never a lossy `display()` fallback.
fn value_to_latex(interp: &Interp, value: &Value) -> Result<String, LatexFail> {
    match value {
        Value::Int(value) => Ok(value.to_string()),
        Value::BigInt(value) => Ok(value.to_string()),
        Value::Rational(value) => Ok(rational_latex(value)),
        Value::Float(value) => float_latex(*value),
        Value::Domain(domain) => match &**domain {
            crate::domains::DomainVal::Complex(value) => complex_latex(value.real(), value.imag()),
            other => Err(unsupported(crate::domains::type_name(other))),
        },
        Value::List(items) => sequence_latex(items.borrow().as_slice()),
        Value::Tuple(items) => sequence_latex(items),
        Value::Tensor(tensor) => tensor_latex(tensor),
        Value::Equation(def) => equation_latex(interp, def),
        Value::Str(_) => Err(LatexFail::latex(
            "latex.of does not support str values — symbolic results exit equations as rendered \
             strings; pass the `equation` value itself for symbolic LaTeX",
        )),
        other => Err(unsupported(&other.type_name())),
    }
}

fn unsupported(kind: &str) -> LatexFail {
    LatexFail::latex(format!(
        "latex.of does not support {kind} values; supported kinds are int, rational, float, \
         complex, numeric list/tuple, rank-1/2 numeric Tensor, and equation"
    ))
}

/// Canonical rational: integers stay integer text, proper fractions become
/// `\frac{p}{q}` with the sign hoisted in front.
fn rational_latex(value: &num_rational::BigRational) -> String {
    if value.denom().is_one() {
        return value.numer().to_string();
    }
    let sign = if value.numer().is_negative() { "-" } else { "" };
    format!(
        "{sign}\\frac{{{}}}{{{}}}",
        value.numer().magnitude(),
        value.denom()
    )
}

/// Finite floats use the language's canonical float text (`2.0`, `2.5`);
/// non-finite floats have no LaTeX form and fail typed.
fn float_latex(value: f64) -> Result<String, LatexFail> {
    if !value.is_finite() {
        return Err(LatexFail::latex(format!(
            "latex.of does not support the non-finite float {value}"
        )));
    }
    Ok(Value::Float(value).display())
}

/// Complex scalar in `a + b i` form; the imaginary sign folds into the
/// connective so `complex(1.0, -2.0)` reads `1.0 - 2.0 i`.
fn complex_latex(real: f64, imag: f64) -> Result<String, LatexFail> {
    if !real.is_finite() || !imag.is_finite() {
        return Err(LatexFail::latex(format!(
            "latex.of does not support the non-finite complex value complex({real:?}, {imag:?})"
        )));
    }
    let real = Value::Float(real).display();
    let connective = if imag.is_sign_negative() { "-" } else { "+" };
    let magnitude = Value::Float(imag.abs()).display();
    Ok(format!("{real} {connective} {magnitude} i"))
}

/// One matrix cell: any supported scalar (never a nested container).
fn scalar_cell(value: &Value) -> Result<String, LatexFail> {
    match value {
        Value::Int(_)
        | Value::BigInt(_)
        | Value::Rational(_)
        | Value::Float(_)
        | Value::Domain(_) => match value {
            Value::Domain(domain) => match &**domain {
                crate::domains::DomainVal::Complex(value) => {
                    complex_latex(value.real(), value.imag())
                }
                other => Err(unsupported(crate::domains::type_name(other))),
            },
            Value::Int(value) => Ok(value.to_string()),
            Value::BigInt(value) => Ok(value.to_string()),
            Value::Rational(value) => Ok(rational_latex(value)),
            Value::Float(value) => float_latex(*value),
            _ => unreachable!("outer match admits only scalar kinds"),
        },
        other => Err(LatexFail::latex(format!(
            "latex.of matrix entries must be numbers, got {}",
            other.type_name()
        ))),
    }
}

/// A list/tuple of numbers is a row vector; a list/tuple of equal-length
/// numeric lists/tuples is a matrix. Anything else fails typed.
fn sequence_latex(items: &[Value]) -> Result<String, LatexFail> {
    if items.is_empty() {
        return Err(LatexFail::latex(
            "latex.of does not support empty lists/tuples — an empty pmatrix has no dimension",
        ));
    }
    let nested = matches!(items[0], Value::List(_) | Value::Tuple(_));
    if !nested {
        let cells = items
            .iter()
            .map(scalar_cell)
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(pmatrix(&[cells]));
    }
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(items.len());
    let mut width = 0usize;
    for (index, row) in items.iter().enumerate() {
        let cells = match row {
            Value::List(row) => row
                .borrow()
                .iter()
                .map(scalar_cell)
                .collect::<Result<Vec<_>, _>>()?,
            Value::Tuple(row) => row.iter().map(scalar_cell).collect::<Result<Vec<_>, _>>()?,
            other => {
                return Err(LatexFail::latex(format!(
                    "latex.of matrix rows must all be lists/tuples, got {} at row {index}",
                    other.type_name()
                )))
            }
        };
        if cells.is_empty() {
            return Err(LatexFail::latex(format!(
                "latex.of matrix row {index} is empty",
            )));
        }
        if index == 0 {
            width = cells.len();
        } else if cells.len() != width {
            return Err(LatexFail::latex(format!(
                "latex.of matrix rows must have equal length: row 0 has {width} entries, row {index} has {}",
                cells.len()
            )));
        }
        rows.push(cells);
    }
    Ok(pmatrix(&rows))
}

/// Rank-1 tensors are row vectors, rank-2 tensors matrices; f64 and complex
/// lanes are supported, every other dtype/rank fails typed.
fn tensor_latex(tensor: &crate::value::TensorVal) -> Result<String, LatexFail> {
    let cell = |index: usize| -> Result<String, LatexFail> {
        match &tensor.data {
            TensorData::F64(data) => float_latex(data[index]),
            TensorData::Complex(data) => complex_latex(data[index].real(), data[index].imag()),
            TensorData::Bool(_) => Err(LatexFail::latex(
                "latex.of does not support bool tensors; supported tensor dtypes are f64 and complex",
            )),
        }
    };
    match tensor.shape.as_slice() {
        [n] => {
            let cells = (0..*n).map(cell).collect::<Result<Vec<_>, _>>()?;
            if cells.is_empty() {
                return Err(LatexFail::latex(
                    "latex.of does not support empty tensors — an empty pmatrix has no dimension",
                ));
            }
            Ok(pmatrix(&[cells]))
        }
        [rows, cols] => {
            if *rows == 0 || *cols == 0 {
                return Err(LatexFail::latex(
                    "latex.of does not support empty tensors — an empty pmatrix has no dimension",
                ));
            }
            let rendered = (0..*rows)
                .map(|row| (0..*cols).map(|col| cell(row * cols + col)).collect())
                .collect::<Result<Vec<Vec<_>>, _>>()?;
            Ok(pmatrix(&rendered))
        }
        shape => Err(LatexFail::latex(format!(
            "latex.of supports rank-1/2 tensors, got rank {}",
            shape.len()
        ))),
    }
}

fn pmatrix(rows: &[Vec<String>]) -> String {
    let body = rows
        .iter()
        .map(|row| row.join(" & "))
        .collect::<Vec<_>>()
        .join(" \\\\ ");
    format!("\\begin{{pmatrix}} {body} \\end{{pmatrix}}")
}

/// Lower an `equation` value to its symbolic form: every parameter becomes a
/// free symbolic variable and the body runs through the real equation engine,
/// so the walked `Sym` AST is the engine's own canonical expression — no
/// string parsing anywhere.
fn equation_latex(
    interp: &Interp,
    def: &Rc<sema_core::math_ast::EquationDef>,
) -> Result<String, LatexFail> {
    let mut mctx = interp.math_ctx_for_equation(def);
    let args: Vec<MathValue> = def
        .params
        .iter()
        .map(|param| MathValue::Sym(Rc::new(Sym::var(&param.name))))
        .collect();
    match mctx.call_def(def, args) {
        Ok(result) => math_value_to_latex(&def.name, &result),
        Err(error) => Err(LatexFail::latex(format!(
            "latex.of: equation '{}' cannot be serialized symbolically: {error}",
            def.name
        ))),
    }
}

/// Serialize the equation engine's result: scalars, symbolic expressions, and
/// dense real/complex vectors/matrices; every other engine value fails typed.
fn math_value_to_latex(name: &str, value: &MathValue) -> Result<String, LatexFail> {
    match value {
        MathValue::Int(value) => Ok(value.to_string()),
        MathValue::Exact(value) => Ok(rational_latex(value)),
        MathValue::Num(value) => float_latex(*value),
        MathValue::Complex(value) => complex_latex(value.real(), value.imag()),
        MathValue::Sym(sym) => sym_to_latex(sym, 0),
        MathValue::Vector(values) => {
            if values.is_empty() {
                return Err(LatexFail::latex(format!(
                    "latex.of: equation '{name}' produced an empty vector",
                )));
            }
            let cells = values
                .iter()
                .map(|value| float_latex(*value))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(pmatrix(&[cells]))
        }
        MathValue::Matrix { rows, cols, data } => {
            if *rows == 0 || *cols == 0 {
                return Err(LatexFail::latex(format!(
                    "latex.of: equation '{name}' produced an empty matrix",
                )));
            }
            let rendered = (0..*rows)
                .map(|row| {
                    (0..*cols)
                        .map(|col| float_latex(data[row * cols + col]))
                        .collect()
                })
                .collect::<Result<Vec<Vec<_>>, _>>()?;
            Ok(pmatrix(&rendered))
        }
        other => Err(LatexFail::latex(format!(
            "latex.of: equation '{name}' produced a {} result, which has no LaTeX serialization",
            math_kind(other)
        ))),
    }
}

fn math_kind(value: &MathValue) -> &'static str {
    match value {
        MathValue::Int(_) | MathValue::Exact(_) | MathValue::Num(_) => "number",
        MathValue::Complex(_) => "complex number",
        MathValue::Bool(_) => "bool",
        MathValue::Truth(_) => "Truth",
        MathValue::Vector(_) => "vector",
        MathValue::Matrix { .. } => "matrix",
        MathValue::ComplexVector(_) => "complex vector",
        MathValue::ComplexMatrix { .. } => "complex matrix",
        MathValue::SparseMatrix(_) => "sparse matrix",
        MathValue::Set(_) => "set",
        MathValue::List(_) => "list",
        MathValue::Tuple(_) => "tuple",
        MathValue::Func(_) => "function",
        MathValue::Sym(_) => "symbolic",
        MathValue::Proof(_) => "proof",
        MathValue::Approx { .. } => "approximation evidence",
        MathValue::LinearProgram(_) => "linear-program evidence",
        MathValue::OptimizationProgram(_) => "optimization-program evidence",
    }
}

/// Whether a factor moves into a `\frac` denominator: a power with a negative
/// exact-integer exponent. Returns the base and the positive exponent.
fn denominator_factor(factor: &Sym) -> Option<(&Sym, num_rational::BigRational)> {
    let Sym::Pow(base, exponent) = factor else {
        return None;
    };
    let Sym::Exact(exponent) = &**exponent else {
        return None;
    };
    if exponent.is_negative() && exponent.denom().is_one() {
        return Some((base, -(*exponent).clone()));
    }
    None
}

/// Walk the equation engine's `Sym` AST into LaTeX source. The depth ceiling
/// mirrors the engine's own expression bound, so any engine-validated value
/// serializes without unbounded recursion.
fn sym_to_latex(sym: &Sym, depth: usize) -> Result<String, LatexFail> {
    if depth > MAX_SYM_DEPTH {
        return Err(LatexFail::resource(format!(
            "latex.of symbolic expression exceeds the {MAX_SYM_DEPTH}-level depth limit"
        )));
    }
    match sym {
        Sym::Exact(value) => Ok(rational_latex(value)),
        Sym::Approx(value) => float_latex(*value),
        Sym::Var(name) => Ok(name.clone()),
        Sym::Add(terms) => {
            let mut out = String::new();
            for (index, term) in terms.iter().enumerate() {
                let rendered = sym_to_latex(term, depth + 1)?;
                if index == 0 {
                    out.push_str(&rendered);
                } else if let Some(magnitude) = rendered.strip_prefix('-') {
                    out.push_str(" - ");
                    out.push_str(magnitude);
                } else {
                    out.push_str(" + ");
                    out.push_str(&rendered);
                }
            }
            Ok(out)
        }
        Sym::Mul(factors) => {
            let mut numerator: Vec<String> = Vec::new();
            let mut denominator: Vec<String> = Vec::new();
            let mut negated = false;
            for (index, factor) in factors.iter().enumerate() {
                if let Some((base, exponent)) = denominator_factor(factor) {
                    let rendered = if exponent.is_one() {
                        sym_to_latex(base, depth + 1)?
                    } else {
                        pow_latex(base, &Sym::Exact(exponent), depth)?
                    };
                    denominator.push(rendered);
                    continue;
                }
                // A leading exact -1 is a sign, not a "1" factor.
                if index == 0 {
                    if let Sym::Exact(value) = factor {
                        if *value == -num_rational::BigRational::one() {
                            negated = true;
                            continue;
                        }
                    }
                }
                let rendered = sym_to_latex(factor, depth + 1)?;
                numerator.push(match factor {
                    Sym::Add(_) => format!("({rendered})"),
                    _ => rendered,
                });
            }
            let numerator = if numerator.is_empty() {
                "1".to_string()
            } else {
                numerator.join(" ")
            };
            let body = if denominator.is_empty() {
                numerator
            } else {
                format!("\\frac{{{numerator}}}{{{}}}", denominator.join(" "))
            };
            Ok(if negated { format!("-{body}") } else { body })
        }
        Sym::Pow(base, exponent) => {
            // Square roots and reciprocals read as their classical forms.
            if let Sym::Exact(value) = &**exponent {
                if value.numer().is_one() && *value.denom() == 2.into() {
                    return Ok(format!("\\sqrt{{{}}}", sym_to_latex(base, depth + 1)?));
                }
                if value.is_negative() && value.denom().is_one() {
                    let positive = -(*value).clone();
                    let rendered = if positive.is_one() {
                        sym_to_latex(base, depth + 1)?
                    } else {
                        pow_latex(base, &Sym::Exact(positive), depth)?
                    };
                    return Ok(format!("\\frac{{1}}{{{rendered}}}"));
                }
            }
            pow_latex(base, exponent, depth)
        }
        Sym::Fun(name, argument) => fun_latex(name, argument, depth),
    }
}

/// `base^{exponent}` with the base parenthesized whenever juxtaposition would
/// misread (sums, products, nested powers, functions, negative scalars).
fn pow_latex(base: &Sym, exponent: &Sym, depth: usize) -> Result<String, LatexFail> {
    let rendered = sym_to_latex(base, depth + 1)?;
    let wrapped = match base {
        Sym::Add(_) | Sym::Mul(_) | Sym::Pow(_, _) | Sym::Fun(_, _) => format!("({rendered})"),
        _ if rendered.starts_with('-') => format!("({rendered})"),
        _ => rendered,
    };
    Ok(format!(
        "{wrapped}^{{{}}}",
        sym_to_latex(exponent, depth + 1)?
    ))
}

/// The canonical unary table maps onto standard LaTeX operator commands the
/// pinned renderer also understands; every other checked engine function stays
/// a plain-word application, which is valid LaTeX math.
fn fun_latex(name: &str, argument: &Sym, depth: usize) -> Result<String, LatexFail> {
    let inner = sym_to_latex(argument, depth + 1)?;
    Ok(match name {
        "sqrt" => format!("\\sqrt{{{inner}}}"),
        "abs" => format!("\\lvert {inner} \\rvert"),
        "sin" | "cos" | "tan" | "sinh" | "cosh" | "tanh" | "exp" | "ln" => {
            format!("\\{name}({inner})")
        }
        "asin" => format!("\\arcsin({inner})"),
        "acos" => format!("\\arccos({inner})"),
        "atan" => format!("\\arctan({inner})"),
        "log2" => format!("\\log_{{2}}({inner})"),
        "log10" => format!("\\log_{{10}}({inner})"),
        _ => format!("{name}({inner})"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sym_latex(sym: &Sym) -> String {
        sym_to_latex(sym, 0)
            .map_err(|failure| failure.message)
            .unwrap()
    }

    /// Exact multi-line Unicode blocks from the pinned txm 0.1.4 renderer.
    /// These bytes are part of the module's reproducibility contract: a txm
    /// version bump that changes layout MUST show up here.
    #[test]
    fn render_pins_exact_unicode_blocks_for_the_fixed_formula_set() {
        for (source, expected) in [
            ("\\frac{1}{2}", " 1 \n───\n 2 \n"),
            ("E = mc^2", "E = mc²\n"),
            ("\\sqrt{x^2+1}", " ┌───────\n╲│ x² + 1\n"),
            (
                "\\sum_{i=0}^{n} i",
                "n      \n━━┓    \n❯     i\n━━┛    \ni = 0  \n",
            ),
            (
                "\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}",
                "⎛ 1    2 ⎞\n⎟        ⎟\n⎝ 3    4 ⎠\n",
            ),
            ("\\frac{1}{2} m v^{2}", " 1    \n───mv²\n 2    \n"),
            ("\\frac{x}{y + 1}", "   x   \n───────\n y + 1 \n"),
            ("\\sin(x)", "sin(x)\n"),
            ("\\lvert x \\rvert", "|x|\n"),
            ("1.0 - 2.0 i", "1.0 - 2.0i\n"),
        ] {
            let rendered = render_source(source)
                .map_err(|failure| failure.message)
                .unwrap();
            assert_eq!(rendered, expected, "render drifted for {source:?}");
        }
    }

    #[test]
    fn render_failures_are_typed_and_carry_the_renderer_message() {
        let malformed = render_source("\\frac{1").unwrap_err();
        assert_eq!(malformed.kind, "LatexError");
        assert!(
            malformed
                .message
                .contains("expected RBrace but reached end of input"),
            "{}",
            malformed.message
        );
        let mismatched = render_source("\\begin{pmatrix} 1 \\end{bmatrix}").unwrap_err();
        assert_eq!(mismatched.kind, "LatexError");
        assert!(
            mismatched
                .message
                .contains("mismatched \\begin{pmatrix} and \\end{bmatrix}"),
            "{}",
            mismatched.message
        );
    }

    #[test]
    fn render_source_bound_is_a_typed_resource_limit() {
        let oversized = "x".repeat(MAX_SOURCE_BYTES + 1);
        let failure = render_source(&oversized).unwrap_err();
        assert_eq!(failure.kind, "ResourceLimit");
        assert!(
            failure.message.contains("4097 bytes") && failure.message.contains("4096-byte"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn rationals_and_floats_serialize_canonically() {
        let half = num_rational::BigRational::new(1.into(), 2.into());
        assert_eq!(rational_latex(&half), "\\frac{1}{2}");
        let negative = num_rational::BigRational::new((-22).into(), 7.into());
        assert_eq!(rational_latex(&negative), "-\\frac{22}{7}");
        let integral = num_rational::BigRational::new(5.into(), 1.into());
        assert_eq!(rational_latex(&integral), "5");
        assert_eq!(float_latex(2.5).unwrap(), "2.5");
        assert_eq!(float_latex(2.0).unwrap(), "2.0");
        let non_finite = float_latex(f64::INFINITY).unwrap_err();
        assert_eq!(non_finite.kind, "LatexError");
        assert_eq!(complex_latex(1.0, -2.0).unwrap(), "1.0 - 2.0 i");
        assert_eq!(complex_latex(0.5, 3.0).unwrap(), "0.5 + 3.0 i");
    }

    #[test]
    fn sym_walker_serializes_powers_products_quotients_and_functions() {
        let x = || Sym::var("x");
        // x^2 + 1
        let poly = Sym::Add(vec![
            Sym::Pow(Box::new(x()), Box::new(Sym::int(2))),
            Sym::int(1),
        ]);
        assert_eq!(sym_latex(&poly), "x^{2} + 1");
        // 1/2 * m * v^2 — the kinetic-energy shape.
        let kinetic = Sym::Mul(vec![
            Sym::ratio(1, 2).unwrap(),
            Sym::var("m"),
            Sym::Pow(Box::new(Sym::var("v")), Box::new(Sym::int(2))),
        ]);
        assert_eq!(sym_latex(&kinetic), "\\frac{1}{2} m v^{2}");
        // x * y^-1 reads as a quotient.
        let quotient = Sym::Mul(vec![
            x(),
            Sym::Pow(Box::new(Sym::var("y")), Box::new(Sym::int(-1))),
        ]);
        assert_eq!(sym_latex(&quotient), "\\frac{x}{y}");
        // sqrt via the 1/2 power, plus the classical reciprocal.
        let root = Sym::Pow(
            Box::new(Sym::Add(vec![
                Sym::Pow(Box::new(x()), Box::new(Sym::int(2))),
                Sym::int(1),
            ])),
            Box::new(Sym::ratio(1, 2).unwrap()),
        );
        assert_eq!(sym_latex(&root), "\\sqrt{x^{2} + 1}");
        let reciprocal = Sym::Pow(Box::new(x()), Box::new(Sym::int(-2)));
        assert_eq!(sym_latex(&reciprocal), "\\frac{1}{x^{2}}");
        // Canonical unary table and the plain-word fallback.
        assert_eq!(
            sym_latex(&Sym::Fun("sin".into(), Box::new(x()))),
            "\\sin(x)"
        );
        assert_eq!(
            sym_latex(&Sym::Fun("asin".into(), Box::new(x()))),
            "\\arcsin(x)"
        );
        assert_eq!(
            sym_latex(&Sym::Fun("log2".into(), Box::new(x()))),
            "\\log_{2}(x)"
        );
        assert_eq!(
            sym_latex(&Sym::Fun("abs".into(), Box::new(x()))),
            "\\lvert x \\rvert"
        );
        assert_eq!(sym_latex(&Sym::Fun("erf".into(), Box::new(x()))), "erf(x)");
        // Subtraction folds the sign into the connective; -1 is a sign.
        let difference = Sym::Add(vec![x(), Sym::int(-3)]);
        assert_eq!(sym_latex(&difference), "x - 3");
        let negated = Sym::Mul(vec![Sym::int(-1), x()]);
        assert_eq!(sym_latex(&negated), "-x");
        // Sum bases parenthesize under powers; exponent renders in braces.
        let squared_sum = Sym::Pow(
            Box::new(Sym::Add(vec![x(), Sym::int(1)])),
            Box::new(Sym::int(2)),
        );
        assert_eq!(sym_latex(&squared_sum), "(x + 1)^{2}");
    }

    #[test]
    fn sym_walker_depth_bound_is_a_typed_resource_limit() {
        let mut deep = Sym::var("x");
        for _ in 0..(MAX_SYM_DEPTH + 2) {
            deep = Sym::Pow(Box::new(deep), Box::new(Sym::int(2)));
        }
        let failure = sym_to_latex(&deep, 0).unwrap_err();
        assert_eq!(failure.kind, "ResourceLimit");
        assert!(failure.message.contains("128-level"), "{}", failure.message);
    }

    #[test]
    fn pmatrix_layout_matches_the_renderer_grammar() {
        let rendered = pmatrix(&[vec!["1".into(), "2".into()], vec!["3".into(), "4".into()]]);
        assert_eq!(rendered, "\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}");
        assert!(render_source(&rendered).is_ok());
    }
}
