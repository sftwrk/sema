//! The one unit table (LANGUAGE §5.55 "Quantities and units of measure",
//! D149, D154–D158).
//!
//! Every consumer of a unit spelling resolves it here: the lexer (which unit
//! symbols may suffix a numeric literal — `250ms`, `2.5nm`, `5mM`), the
//! runtime quantity domain (`Quantity(2.16e-10, "m^2/s")`, `.to("um^2/s")`),
//! the static checker (`Quantity[m/s]` annotations, literal dimensions), the
//! physical constants of `std.units`, and the readable display of a quantity.
//! A unit is a scale to SI base units plus an exponent vector over the seven
//! SI base dimensions.
//!
//! # Resolving one unit symbol
//!
//! A symbol resolves in exactly two steps, over fixed tables:
//!
//! 1. **Exact symbol first.** If the whole spelling is a named unit it is that
//!    unit: `m` is the metre (never the milli prefix), `M` is molar (never the
//!    mega prefix), `min` is the minute, `mol` the mole, `cd` the candela,
//!    `Pa` the pascal, `h` the hour, `T` the tesla, `Da` the dalton.
//! 2. **Otherwise one SI prefix + one prefixable unit.** The spelling must
//!    split into a prefix from [`PREFIXES`] followed by a [`Unit`] whose
//!    `prefixable` flag is set: `ms` = milli·second, `mM` = milli·molar,
//!    `Mm` = mega·metre, `kDa` = kilo·dalton, `pS` = pico·siemens, `uM` /
//!    `µM` = micro·molar. Units such as `min`, `h`, `day`, `angstrom`, `atm`
//!    take no prefix.
//!
//! The tables are built so that step 2 never has two candidate splits and no
//! prefixed spelling is shadowed by an exact symbol; the unit tests enumerate
//! every prefix × prefixable-unit spelling to prove it. Matching is
//! case-sensitive (`mS` millisiemens, `ms` millisecond).
//!
//! # Unit expressions
//!
//! Compound units are written as a unit expression at a constructor or
//! conversion boundary (`Quantity(1e8, "M^-1*s^-1")`, `q.to("um^2/s")`) and
//! inside the `Quantity[...]` annotation:
//!
//! ```text
//! unit_expr = factor { ( "*" | "·" | " " | "/" ) factor } ;   (* left-assoc *)
//! factor    = atom [ "^" [ "-" | "+" ] DIGITS ] ;
//! atom      = SYMBOL | "1" | "(" unit_expr ")" ;
//! ```
//!
//! `/` divides by the next factor only (`J/mol/K` = `J/(mol*K)`).
//!
//! # Temperature
//!
//! Kelvin is the only temperature unit. Celsius and Fahrenheit are affine
//! (zero-offset) scales, so they cannot be a multiplicative unit; a
//! `degC`/`°C`/`degF` spelling is rejected with a pointer to the explicit
//! `celsius(x)` / `q.to_celsius()` conversions.

/// Exponents over the seven SI base dimensions, in this order.
pub type Dims = [i16; 7];

/// Names of the seven SI base dimensions, in [`Dims`] order.
pub const DIMENSION_NAMES: [&str; 7] = [
    "length",
    "mass",
    "time",
    "current",
    "temperature",
    "amount",
    "luminosity",
];

pub const DIMENSIONLESS: Dims = [0; 7];
pub const LENGTH: Dims = [1, 0, 0, 0, 0, 0, 0];
pub const MASS: Dims = [0, 1, 0, 0, 0, 0, 0];
pub const TIME: Dims = [0, 0, 1, 0, 0, 0, 0];
pub const CURRENT: Dims = [0, 0, 0, 1, 0, 0, 0];
pub const TEMPERATURE: Dims = [0, 0, 0, 0, 1, 0, 0];
pub const AMOUNT: Dims = [0, 0, 0, 0, 0, 1, 0];
pub const LUMINOSITY: Dims = [0, 0, 0, 0, 0, 0, 1];

const FREQUENCY: Dims = [0, 0, -1, 0, 0, 0, 0];
const FORCE: Dims = [1, 1, -2, 0, 0, 0, 0];
const PRESSURE: Dims = [-1, 1, -2, 0, 0, 0, 0];
const ENERGY: Dims = [2, 1, -2, 0, 0, 0, 0];
const POWER: Dims = [2, 1, -3, 0, 0, 0, 0];
const CHARGE: Dims = [0, 0, 1, 1, 0, 0, 0];
const VOLTAGE: Dims = [2, 1, -3, -1, 0, 0, 0];
const CAPACITANCE: Dims = [-2, -1, 4, 2, 0, 0, 0];
const RESISTANCE: Dims = [2, 1, -3, -2, 0, 0, 0];
const CONDUCTANCE: Dims = [-2, -1, 3, 2, 0, 0, 0];
const MAGNETIC_FLUX: Dims = [2, 1, -2, -1, 0, 0, 0];
const FLUX_DENSITY: Dims = [0, 1, -2, -1, 0, 0, 0];
const INDUCTANCE: Dims = [2, 1, -2, -2, 0, 0, 0];
const VOLUME: Dims = [3, 0, 0, 0, 0, 0, 0];
const CONCENTRATION: Dims = [-3, 0, 0, 0, 0, 1, 0];
const ILLUMINANCE: Dims = [-2, 0, 0, 0, 0, 0, 1];
const SPECIFIC_ENERGY: Dims = [2, 0, -2, 0, 0, 0, 0];
const CATALYTIC_ACTIVITY: Dims = [0, 0, -1, 0, 0, 1, 0];

/// One named unit: `magnitude * scale` is the SI base-unit value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    pub symbol: &'static str,
    pub name: &'static str,
    pub scale: f64,
    pub dims: Dims,
    /// Accepts an SI prefix (`nm`, `kDa`, `mM`).
    pub prefixable: bool,
}

const fn unit(
    symbol: &'static str,
    name: &'static str,
    scale: f64,
    dims: Dims,
    prefixable: bool,
) -> Unit {
    Unit {
        symbol,
        name,
        scale,
        dims,
        prefixable,
    }
}

/// Every named unit. Alternate spellings the D-8 decision requires (`Å` for
/// `angstrom`, `Ω` for `ohm`) are separate rows with the same definition.
pub const UNITS: &[Unit] = &[
    // SI base units (the kilogram is `k` + `g`).
    unit("m", "metre", 1.0, LENGTH, true),
    unit("g", "gram", 1e-3, MASS, true),
    unit("s", "second", 1.0, TIME, true),
    unit("A", "ampere", 1.0, CURRENT, true),
    unit("K", "kelvin", 1.0, TEMPERATURE, true),
    unit("mol", "mole", 1.0, AMOUNT, true),
    unit("cd", "candela", 1.0, LUMINOSITY, true),
    // Coherent SI derived units.
    unit("rad", "radian", 1.0, DIMENSIONLESS, true),
    unit("Hz", "hertz", 1.0, FREQUENCY, true),
    unit("N", "newton", 1.0, FORCE, true),
    unit("Pa", "pascal", 1.0, PRESSURE, true),
    unit("J", "joule", 1.0, ENERGY, true),
    unit("W", "watt", 1.0, POWER, true),
    unit("C", "coulomb", 1.0, CHARGE, true),
    unit("V", "volt", 1.0, VOLTAGE, true),
    unit("F", "farad", 1.0, CAPACITANCE, true),
    unit("ohm", "ohm", 1.0, RESISTANCE, true),
    unit("Ω", "ohm", 1.0, RESISTANCE, true),
    unit("S", "siemens", 1.0, CONDUCTANCE, true),
    unit("Wb", "weber", 1.0, MAGNETIC_FLUX, true),
    unit("T", "tesla", 1.0, FLUX_DENSITY, true),
    unit("H", "henry", 1.0, INDUCTANCE, true),
    unit("sr", "steradian", 1.0, DIMENSIONLESS, true),
    unit("lm", "lumen", 1.0, LUMINOSITY, true),
    unit("lx", "lux", 1.0, ILLUMINANCE, true),
    unit("Bq", "becquerel", 1.0, FREQUENCY, true),
    unit("Gy", "gray", 1.0, SPECIFIC_ENERGY, true),
    unit("Sv", "sievert", 1.0, SPECIFIC_ENERGY, true),
    unit("kat", "katal", 1.0, CATALYTIC_ACTIVITY, true),
    // Accepted non-SI units.
    unit("L", "litre", 1e-3, VOLUME, true),
    unit("M", "molar (mol/L)", 1e3, CONCENTRATION, true),
    unit("Da", "dalton", 1.660_539_066_60e-27, MASS, true),
    unit("eV", "electronvolt", 1.602_176_634e-19, ENERGY, true),
    unit("cal", "thermochemical calorie", 4.184, ENERGY, true),
    unit("bar", "bar", 1e5, PRESSURE, true),
    unit("min", "minute", 60.0, TIME, false),
    unit("h", "hour", 3_600.0, TIME, false),
    unit("day", "day", 86_400.0, TIME, false),
    unit("angstrom", "ångström", 1e-10, LENGTH, false),
    unit("Å", "ångström", 1e-10, LENGTH, false),
    unit("atm", "standard atmosphere", 101_325.0, PRESSURE, false),
];

/// One SI prefix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prefix {
    pub symbol: &'static str,
    pub name: &'static str,
    pub scale: f64,
}

const fn prefix(symbol: &'static str, name: &'static str, scale: f64) -> Prefix {
    Prefix {
        symbol,
        name,
        scale,
    }
}

/// The SI prefixes (2022 set). Micro is spelled `u`, `µ` (U+00B5), or `μ`
/// (U+03BC).
pub const PREFIXES: &[Prefix] = &[
    prefix("Q", "quetta", 1e30),
    prefix("R", "ronna", 1e27),
    prefix("Y", "yotta", 1e24),
    prefix("Z", "zetta", 1e21),
    prefix("E", "exa", 1e18),
    prefix("P", "peta", 1e15),
    prefix("T", "tera", 1e12),
    prefix("G", "giga", 1e9),
    prefix("M", "mega", 1e6),
    prefix("k", "kilo", 1e3),
    prefix("h", "hecto", 1e2),
    prefix("da", "deca", 1e1),
    prefix("d", "deci", 1e-1),
    prefix("c", "centi", 1e-2),
    prefix("m", "milli", 1e-3),
    prefix("u", "micro", 1e-6),
    prefix("µ", "micro", 1e-6),
    prefix("μ", "micro", 1e-6),
    prefix("n", "nano", 1e-9),
    prefix("p", "pico", 1e-12),
    prefix("f", "femto", 1e-15),
    prefix("a", "atto", 1e-18),
    prefix("z", "zepto", 1e-21),
    prefix("y", "yocto", 1e-24),
    prefix("r", "ronto", 1e-27),
    prefix("q", "quecto", 1e-30),
];

/// The seven SI base units, in [`Dims`] order.
pub const SI_BASE_UNITS: &[(&str, Dims)] = &[
    ("m", LENGTH),
    ("kg", MASS),
    ("s", TIME),
    ("A", CURRENT),
    ("K", TEMPERATURE),
    ("mol", AMOUNT),
    ("cd", LUMINOSITY),
];

/// Coherent SI derived units (scale 1), used for readable canonical spellings.
pub const SI_DERIVED_UNITS: &[(&str, Dims)] = &[
    ("rad", DIMENSIONLESS),
    ("Hz", FREQUENCY),
    ("N", FORCE),
    ("Pa", PRESSURE),
    ("J", ENERGY),
    ("W", POWER),
    ("C", CHARGE),
    ("V", VOLTAGE),
    ("F", CAPACITANCE),
    ("ohm", RESISTANCE),
    ("S", CONDUCTANCE),
    ("Wb", MAGNETIC_FLUX),
    ("T", FLUX_DENSITY),
    ("H", INDUCTANCE),
    ("sr", DIMENSIONLESS),
    ("lm", LUMINOSITY),
    ("lx", ILLUMINANCE),
    ("Bq", FREQUENCY),
    ("Gy", SPECIFIC_ENERGY),
    ("Sv", SPECIFIC_ENERGY),
    ("kat", CATALYTIC_ACTIVITY),
];

/// Derived units that never name a computed dimension when printing: their
/// dimension reads better in base units (`1/s`, not `Bq`; `cd`, not `lm`;
/// `J/kg`, not `Gy`) or is dimensionless (`rad`, `sr`). They stay accepted
/// input units.
const NON_CANONICAL_DERIVED: &[&str] = &["rad", "Hz", "sr", "lm", "lx", "Bq", "Gy", "Sv", "kat"];

/// Readable names for common dimensions, used in diagnostics
/// (`cannot add length (m) to time (s)`) and hovers. Purely descriptive: the
/// annotation spelling is `Quantity[<unit expression>]`, never these names.
pub const NAMED_DIMENSIONS: &[(&str, Dims)] = &[
    ("length", LENGTH),
    ("mass", MASS),
    ("time", TIME),
    ("current", CURRENT),
    ("temperature", TEMPERATURE),
    ("amount", AMOUNT),
    ("luminosity", LUMINOSITY),
    ("area", [2, 0, 0, 0, 0, 0, 0]),
    ("volume", VOLUME),
    ("frequency", FREQUENCY),
    ("velocity", [1, 0, -1, 0, 0, 0, 0]),
    ("acceleration", [1, 0, -2, 0, 0, 0, 0]),
    ("momentum", [1, 1, -1, 0, 0, 0, 0]),
    ("force", FORCE),
    ("pressure", PRESSURE),
    ("energy", ENERGY),
    ("power", POWER),
    ("charge", CHARGE),
    ("voltage", VOLTAGE),
    ("capacitance", CAPACITANCE),
    ("resistance", RESISTANCE),
    ("conductance", CONDUCTANCE),
    ("magnetic flux", MAGNETIC_FLUX),
    ("magnetic flux density", FLUX_DENSITY),
    ("inductance", INDUCTANCE),
    ("electric field", [1, 1, -3, -1, 0, 0, 0]),
    ("permittivity", [-3, -1, 4, 2, 0, 0, 0]),
    ("concentration", CONCENTRATION),
    ("density", [-3, 1, 0, 0, 0, 0, 0]),
    ("diffusivity", [2, 0, -1, 0, 0, 0, 0]),
    ("dynamic viscosity", [-1, 1, -1, 0, 0, 0, 0]),
    ("molar mass", [0, 1, 0, 0, 0, -1, 0]),
    ("molar energy", [2, 1, -2, 0, 0, -1, 0]),
    ("entropy", [2, 1, -2, 0, -1, 0, 0]),
    ("molar entropy", [2, 1, -2, 0, -1, -1, 0]),
    ("second-order rate constant", [3, 0, -1, 0, 0, -1, 0]),
];

/// One physical constant (CODATA 2018 recommended values; the 2019 SI
/// defining constants are exact). `std.units` exports each by `name`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constant {
    pub name: &'static str,
    pub description: &'static str,
    pub value_si: f64,
    pub dims: Dims,
    /// The unit the constant prints in; resolves to `dims` at scale 1.
    pub unit: &'static str,
}

const fn constant(
    name: &'static str,
    description: &'static str,
    value_si: f64,
    dims: Dims,
    unit: &'static str,
) -> Constant {
    Constant {
        name,
        description,
        value_si,
        dims,
        unit,
    }
}

// The 2019 SI defining constants; the derived exact constants are computed
// from them so `R == N_A * k_B` holds bit for bit.
const H_PLANCK: f64 = 6.626_070_15e-34;
const E_CHARGE: f64 = 1.602_176_634e-19;
const K_B: f64 = 1.380_649e-23;
const N_A: f64 = 6.022_140_76e23;

/// The physical constants (CODATA 2018).
pub const CONSTANTS: &[Constant] = &[
    constant(
        "c_light",
        "speed of light in vacuum (exact)",
        299_792_458.0,
        [1, 0, -1, 0, 0, 0, 0],
        "m/s",
    ),
    constant(
        "h_planck",
        "Planck constant (exact)",
        H_PLANCK,
        [2, 1, -1, 0, 0, 0, 0],
        "J*s",
    ),
    constant(
        "hbar",
        "reduced Planck constant (exact: h/2π)",
        H_PLANCK / (2.0 * std::f64::consts::PI),
        [2, 1, -1, 0, 0, 0, 0],
        "J*s",
    ),
    constant(
        "e_charge",
        "elementary charge (exact)",
        E_CHARGE,
        CHARGE,
        "C",
    ),
    constant(
        "k_B",
        "Boltzmann constant (exact)",
        K_B,
        [2, 1, -2, 0, -1, 0, 0],
        "J/K",
    ),
    constant(
        "N_A",
        "Avogadro constant (exact)",
        N_A,
        [0, 0, 0, 0, 0, -1, 0],
        "1/mol",
    ),
    constant(
        "R",
        "molar gas constant (exact: N_A k_B)",
        N_A * K_B,
        [2, 1, -2, 0, -1, -1, 0],
        "J/(mol*K)",
    ),
    constant(
        "F_faraday",
        "Faraday constant (exact: N_A e)",
        N_A * E_CHARGE,
        [0, 0, 1, 1, 0, -1, 0],
        "C/mol",
    ),
    constant(
        "epsilon_0",
        "vacuum electric permittivity",
        8.854_187_812_8e-12,
        [-3, -1, 4, 2, 0, 0, 0],
        "F/m",
    ),
    constant(
        "mu_0",
        "vacuum magnetic permeability",
        1.256_637_062_12e-6,
        [1, 1, -2, -2, 0, 0, 0],
        "N/A^2",
    ),
    constant(
        "G_newton",
        "Newtonian constant of gravitation",
        6.674_30e-11,
        [3, -1, -2, 0, 0, 0, 0],
        "m^3/(kg*s^2)",
    ),
    constant("m_e", "electron mass", 9.109_383_701_5e-31, MASS, "kg"),
    constant("m_p", "proton mass", 1.672_621_923_69e-27, MASS, "kg"),
    constant(
        "m_u",
        "atomic mass constant (1 Da)",
        1.660_539_066_60e-27,
        MASS,
        "kg",
    ),
    constant(
        "g_n",
        "standard acceleration of gravity (exact)",
        9.806_65,
        [1, 0, -2, 0, 0, 0, 0],
        "m/s^2",
    ),
];

/// A physical constant by its `std.units` name.
pub fn constant_named(name: &str) -> Option<&'static Constant> {
    CONSTANTS.iter().find(|constant| constant.name == name)
}

/// Why a unit spelling did not resolve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnitError {
    /// No unit (with or without a prefix) has this symbol.
    Unknown(String),
    /// A malformed unit expression.
    Syntax(String),
    /// An affine temperature scale (`degC`): use `celsius(x)`.
    Affine(String),
    /// Over the length/factor/exponent bounds.
    Resource(String),
}

impl std::fmt::Display for UnitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(symbol) => write!(f, "unknown unit `{symbol}`"),
            Self::Syntax(message) | Self::Resource(message) => f.write_str(message),
            Self::Affine(symbol) => write!(
                f,
                "`{symbol}` is an affine temperature scale, not a unit; quantities use kelvin (`310K`) — convert with `celsius(37.0)` and `t.to_celsius()`"
            ),
        }
    }
}

/// How one symbol resolved: an optional SI prefix and the named unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Symbol {
    pub prefix: Option<&'static Prefix>,
    pub unit: &'static Unit,
}

impl Symbol {
    pub fn scale(&self) -> f64 {
        self.prefix.map_or(1.0, |prefix| prefix.scale) * self.unit.scale
    }

    /// `nanometre`, `millimolar (mol/L)`, `kelvin`.
    pub fn name(&self) -> String {
        match self.prefix {
            Some(prefix) => format!("{}{}", prefix.name, self.unit.name),
            None => self.unit.name.to_string(),
        }
    }
}

const AFFINE_SPELLINGS: &[&str] = &[
    "degC",
    "°C",
    "℃",
    "celsius",
    "degF",
    "°F",
    "℉",
    "fahrenheit",
];

/// Resolve ONE unit symbol (no operators, no exponent): exact symbol first,
/// then a unique SI prefix + prefixable unit split (see the module docs).
pub fn symbol(spelling: &str) -> Result<Symbol, UnitError> {
    if let Some(unit) = UNITS.iter().find(|unit| unit.symbol == spelling) {
        return Ok(Symbol { prefix: None, unit });
    }
    if AFFINE_SPELLINGS.contains(&spelling) {
        return Err(UnitError::Affine(spelling.to_string()));
    }
    let mut found = None;
    for prefix in PREFIXES {
        let Some(rest) = spelling.strip_prefix(prefix.symbol) else {
            continue;
        };
        if let Some(unit) = UNITS
            .iter()
            .find(|unit| unit.prefixable && unit.symbol == rest)
        {
            // The tables admit at most one split (proved by the tests); a
            // second one would be an ambiguous spelling, so fail closed.
            if found.is_some() {
                return Err(UnitError::Unknown(spelling.to_string()));
            }
            found = Some(Symbol {
                prefix: Some(prefix),
                unit,
            });
        }
    }
    found.ok_or_else(|| UnitError::Unknown(spelling.to_string()))
}

const MAX_UNIT_EXPR_BYTES: usize = 128;
const MAX_UNIT_FACTORS: usize = 16;
const MAX_UNIT_DEPTH: usize = 8;

/// Resolve a unit expression (`nm`, `m^2/s`, `M^-1*s^-1`, `J/(mol*K)`,
/// `kg m^2`) to its SI scale and dimensions.
pub fn resolve(spelling: &str) -> Result<(f64, Dims), UnitError> {
    if spelling.len() > MAX_UNIT_EXPR_BYTES {
        return Err(UnitError::Resource(format!(
            "unit expression exceeds {MAX_UNIT_EXPR_BYTES} bytes"
        )));
    }
    let mut parser = ExprParser {
        src: spelling,
        pos: 0,
        factors: 0,
    };
    parser.skip_spaces();
    if parser.at_end() {
        return Err(UnitError::Syntax("empty unit expression".into()));
    }
    let result = parser.product(0)?;
    parser.skip_spaces();
    if !parser.at_end() {
        return Err(UnitError::Syntax(format!(
            "unexpected `{}` in unit expression `{spelling}`",
            &spelling[parser.pos..]
        )));
    }
    if !result.0.is_finite() || result.0 == 0.0 {
        return Err(UnitError::Resource(format!(
            "unit expression `{spelling}` has a scale outside the finite f64 range"
        )));
    }
    Ok(result)
}

/// The dimensions a unit expression denotes (its scale is irrelevant to a
/// dimension: `Quantity[nm]` and `Quantity[m]` are the same type).
pub fn dims_of(spelling: &str) -> Result<Dims, UnitError> {
    resolve(spelling).map(|(_, dims)| dims)
}

/// A literal suffix: one symbol, optionally `^int` (`nm`, `s^2`, `s^-1`).
/// The lexer accepts exactly what this accepts.
pub fn literal_unit(spelling: &str) -> Result<(f64, Dims), UnitError> {
    let (name, exponent) = match spelling.split_once('^') {
        Some((name, exponent)) => (name, Some(exponent)),
        None => (spelling, None),
    };
    let base = symbol(name)?;
    let exponent = match exponent {
        Some(text) => parse_exponent(text, spelling)?,
        None => 1,
    };
    let dims = scale_dims(base.unit.dims, exponent)?;
    let scale = base.scale().powi(i32::from(exponent));
    if !scale.is_finite() || scale == 0.0 {
        return Err(UnitError::Resource(format!(
            "unit `{spelling}` has a scale outside the finite f64 range"
        )));
    }
    Ok((scale, dims))
}

fn parse_exponent(text: &str, spelling: &str) -> Result<i16, UnitError> {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(UnitError::Syntax(format!(
            "unit exponent in `{spelling}` must be an integer"
        )));
    }
    text.parse::<i16>()
        .ok()
        .filter(|exponent| exponent.unsigned_abs() <= MAX_EXPONENT.unsigned_abs())
        .ok_or_else(|| {
            UnitError::Resource(format!(
                "unit exponent in `{spelling}` exceeds ±{MAX_EXPONENT}"
            ))
        })
}

/// The one bound on a dimension exponent, shared by unit expressions, quantity
/// arithmetic, and the checker: every representable dimension prints and parses
/// back (`m^64`), so serialization round-trips losslessly.
pub const MAX_EXPONENT: i16 = 64;

fn bounded(exponent: Option<i16>) -> Result<i16, UnitError> {
    exponent
        .filter(|exponent| exponent.unsigned_abs() <= MAX_EXPONENT.unsigned_abs())
        .ok_or_else(|| UnitError::Resource(format!("dimension exponent exceeds ±{MAX_EXPONENT}")))
}

/// `dims` raised to an integer power, every exponent within ±[`MAX_EXPONENT`].
pub fn scale_dims(dims: Dims, exponent: i16) -> Result<Dims, UnitError> {
    let mut out = DIMENSIONLESS;
    for (target, dim) in out.iter_mut().zip(dims) {
        *target = bounded(dim.checked_mul(exponent))?;
    }
    Ok(out)
}

/// The product dimension `left + right` (or quotient with `right` negated),
/// every exponent within ±[`MAX_EXPONENT`].
pub fn add_dims(left: Dims, right: Dims) -> Result<Dims, UnitError> {
    let mut out = DIMENSIONLESS;
    for index in 0..7 {
        out[index] = bounded(left[index].checked_add(right[index]))?;
    }
    Ok(out)
}

struct ExprParser<'a> {
    src: &'a str,
    pos: usize,
    factors: usize,
}

impl ExprParser<'_> {
    fn at_end(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn skip_spaces(&mut self) -> bool {
        let start = self.pos;
        while self.peek() == Some(' ') {
            self.pos += 1;
        }
        self.pos > start
    }

    fn syntax(&self, message: &str) -> UnitError {
        UnitError::Syntax(format!("{message} in unit expression `{}`", self.src))
    }

    fn product(&mut self, depth: usize) -> Result<(f64, Dims), UnitError> {
        if depth > MAX_UNIT_DEPTH {
            return Err(UnitError::Resource(format!(
                "unit expression nests deeper than {MAX_UNIT_DEPTH}"
            )));
        }
        let (mut scale, mut dims) = self.factor(depth)?;
        loop {
            let spaced = self.skip_spaces();
            let divide = match self.peek() {
                Some('*') | Some('·') => false,
                Some('/') => true,
                Some(c) if spaced && (is_symbol_char(c) || c == '(' || c == '1') => {
                    // Juxtaposition: `kg m^2`.
                    let (s, d) = self.factor(depth)?;
                    scale *= s;
                    dims = add_dims(dims, d)?;
                    continue;
                }
                _ => return Ok((scale, dims)),
            };
            self.pos += self.peek().map_or(1, char::len_utf8);
            self.skip_spaces();
            let (s, d) = self.factor(depth)?;
            if divide {
                scale /= s;
                dims = add_dims(dims, scale_dims(d, -1)?)?;
            } else {
                scale *= s;
                dims = add_dims(dims, d)?;
            }
        }
    }

    fn factor(&mut self, depth: usize) -> Result<(f64, Dims), UnitError> {
        self.factors += 1;
        if self.factors > MAX_UNIT_FACTORS {
            return Err(UnitError::Resource(format!(
                "unit expression exceeds {MAX_UNIT_FACTORS} factors"
            )));
        }
        let (scale, dims) = match self.peek() {
            Some('(') => {
                self.pos += 1;
                self.skip_spaces();
                let inner = self.product(depth + 1)?;
                self.skip_spaces();
                if self.peek() != Some(')') {
                    return Err(self.syntax("missing `)`"));
                }
                self.pos += 1;
                inner
            }
            Some('1') => {
                self.pos += 1;
                (1.0, DIMENSIONLESS)
            }
            Some(c) if is_symbol_char(c) => {
                let start = self.pos;
                while self.peek().is_some_and(is_symbol_char) {
                    self.pos += self.peek().map_or(1, char::len_utf8);
                }
                let found = symbol(&self.src[start..self.pos])?;
                (found.scale(), found.unit.dims)
            }
            Some(c) => return Err(self.syntax(&format!("unexpected `{c}`"))),
            None => return Err(self.syntax("missing unit after operator")),
        };
        if self.peek() != Some('^') {
            return Ok((scale, dims));
        }
        self.pos += 1;
        let start = self.pos;
        if matches!(self.peek(), Some('-') | Some('+')) {
            self.pos += 1;
        }
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        let exponent = parse_exponent(&self.src[start..self.pos], self.src)?;
        let powered = scale.powi(i32::from(exponent));
        Ok((powered, scale_dims(dims, exponent)?))
    }
}

/// A character that may appear in a unit symbol: ASCII letters plus the
/// micro (`µ`, `μ`), ångström (`Å`), and ohm (`Ω`) signs. The lexer uses the
/// same predicate for literal suffixes.
pub fn is_symbol_char(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, 'µ' | 'μ' | 'Å' | 'Ω' | '°' | '℃' | '℉')
}

/// The readable name of a dimension (`length`, `concentration`), if it has one.
pub fn dimension_name(dims: Dims) -> Option<&'static str> {
    NAMED_DIMENSIONS
        .iter()
        .find(|(_, candidate)| *candidate == dims)
        .map(|(name, _)| *name)
}

/// `length (m)`, `concentration (mol/m^3)`, `dimension m^3*kg (m^3*kg)` —
/// how diagnostics name a dimension.
pub fn describe_dims(dims: Dims) -> String {
    let unit = canonical_unit(dims);
    match dimension_name(dims) {
        Some(name) => format!("{name} ({unit})"),
        None if dims == DIMENSIONLESS => "dimensionless (1)".to_string(),
        None => format!("dimension {unit}"),
    }
}

fn base_spelling(dims: Dims) -> (String, usize) {
    let mut numerator = Vec::new();
    let mut denominator = Vec::new();
    for ((name, _), exponent) in SI_BASE_UNITS.iter().zip(dims) {
        let power = |e: u16| {
            if e == 1 {
                (*name).to_string()
            } else {
                format!("{name}^{e}")
            }
        };
        if exponent > 0 {
            numerator.push(power(exponent.unsigned_abs()));
        } else if exponent < 0 {
            denominator.push(power(exponent.unsigned_abs()));
        }
    }
    let count = numerator.len() + denominator.len();
    (join_fraction(&numerator, &denominator), count)
}

fn join_fraction(numerator: &[String], denominator: &[String]) -> String {
    let top = if numerator.is_empty() {
        "1".to_string()
    } else {
        numerator.join("*")
    };
    match denominator.len() {
        0 => top,
        1 => format!("{top}/{}", denominator[0]),
        _ => format!("{top}/({})", denominator.join("*")),
    }
}

/// One deterministic coherent SI spelling for a dimension vector (scale 1):
/// a named derived unit (`J`; never `Hz`, so rates print `1/s`), a base-unit fraction (`m^2/s`, `mol/m^3`), or
/// a derived unit times base units when that is strictly shorter
/// (`J/(mol*K)`, `Pa*s`, `F/m`). Always parseable by [`resolve`].
pub fn canonical_unit(dims: Dims) -> String {
    if dims == DIMENSIONLESS {
        return "1".into();
    }
    if let Some((name, _)) = SI_DERIVED_UNITS
        .iter()
        .chain(SI_BASE_UNITS)
        // `1/s` reads as a rate; `Hz` stays an accepted input unit.
        .find(|(name, d)| *d == dims && !NON_CANONICAL_DERIVED.contains(name))
    {
        return (*name).into();
    }
    let (plain, plain_factors) = base_spelling(dims);
    let mut best: Option<(usize, String)> = None;
    for (name, derived) in SI_DERIVED_UNITS {
        if NON_CANONICAL_DERIVED.contains(name) {
            continue;
        }
        let mut rest = dims;
        let mut representable = true;
        for index in 0..7 {
            match rest[index].checked_sub(derived[index]) {
                Some(exponent) => rest[index] = exponent,
                None => representable = false,
            }
        }
        if !representable {
            continue;
        }
        // Only readable leftovers: `Pa*s`, `J/(K*mol)`, `W/m^2` — never `N*s^3`.
        if rest.iter().any(|&exponent| exponent > 1 || exponent < -3) {
            continue;
        }
        let (_, factors) = base_spelling(rest);
        if factors + 1 >= plain_factors || best.as_ref().is_some_and(|(n, _)| factors + 1 >= *n) {
            continue;
        }
        let mut numerator = vec![(*name).to_string()];
        let mut denominator = Vec::new();
        for ((base, _), exponent) in SI_BASE_UNITS.iter().zip(rest) {
            let power = |e: u16| {
                if e == 1 {
                    (*base).to_string()
                } else {
                    format!("{base}^{e}")
                }
            };
            if exponent > 0 {
                numerator.push(power(exponent.unsigned_abs()));
            } else if exponent < 0 {
                denominator.push(power(exponent.unsigned_abs()));
            }
        }
        best = Some((factors + 1, join_fraction(&numerator, &denominator)));
    }
    best.map_or(plain, |(_, spelling)| spelling)
}

/// The unit a value of these dimensions prints in when it carries no unit of
/// its own, and the magnitude in it.
///
/// A duration picks the largest of `ns`/`us`/`ms`/`s` that keeps the
/// magnitude at least 1, and `min`/`h` only for a whole number of them, so
/// `0.25 s` prints `250 ms`, `90 s` prints `90 s`, and `7200 s` prints `2 h`.
/// Every other dimension prints in its canonical coherent SI spelling.
pub fn display_unit(value_si: f64, dims: Dims) -> (f64, String) {
    if dims != TIME {
        return (value_si, canonical_unit(dims));
    }
    let magnitude = value_si.abs();
    let whole = |scale: f64| magnitude >= scale && (value_si / scale).fract() == 0.0;
    let (symbol, scale) = if magnitude == 0.0 {
        ("s", 1.0)
    } else if whole(3_600.0) {
        ("h", 3_600.0)
    } else if whole(60.0) {
        ("min", 60.0)
    } else if magnitude >= 1.0 {
        ("s", 1.0)
    } else if magnitude >= 1e-3 {
        ("ms", 1e-3)
    } else if magnitude >= 1e-6 {
        ("us", 1e-6)
    } else {
        ("ns", 1e-9)
    };
    (value_si / scale, symbol.to_string())
}

/// `250 ms`, `2.5 nm`, `9.81 m/s^2`. A quantity that carries a unit (its
/// literal's, its constructor's, or the one `.to(u)` chose) prints in it;
/// otherwise [`display_unit`] picks one. Magnitudes are rounded to 12
/// significant digits so a round trip through SI (`0.3 s` → `300 ms`) does
/// not print binary-fraction noise.
pub fn display(value_si: f64, dims: Dims, unit: Option<&str>) -> String {
    let (value, symbol) =
        match unit.and_then(|unit| resolve(unit).ok().map(|(scale, _)| (unit, scale))) {
            Some((unit, scale)) => (value_si / scale, unit.to_string()),
            None => display_unit(value_si, dims),
        };
    format!("{} {symbol}", format_magnitude(value))
}

/// Round to 12 significant digits (see [`display`]).
///
/// Very small or very large magnitudes use exponent notation (`2.16e-10`,
/// `6.02214076e23`), matching how scientists write them.
pub fn format_magnitude(value: f64) -> String {
    let rounded = round_magnitude(value);
    let magnitude = rounded.abs();
    if rounded != 0.0 && rounded.is_finite() && !(1e-4..1e16).contains(&magnitude) {
        format!("{rounded:e}")
    } else {
        format!("{rounded}")
    }
}

/// The magnitude [`format_magnitude`] prints, as a number: `value` rounded
/// to 12 significant decimal digits.
pub fn round_magnitude(value: f64) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    format!("{value:.11e}").parse().unwrap_or(value)
}

/// A hover description of one unit spelling: `nm — nanometre = 1e-9 m
/// (length)`. `None` when the spelling is not a unit expression.
pub fn describe(spelling: &str) -> Option<String> {
    let (scale, dims) = resolve(spelling).ok()?;
    let named = symbol(spelling)
        .ok()
        .map(|found| format!(" — {}", found.name()))
        .unwrap_or_default();
    Some(format!(
        "{spelling}{named} = {} {} ({})",
        format_magnitude(scale),
        canonical_unit(dims),
        dimension_name(dims).unwrap_or(if dims == DIMENSIONLESS {
            "dimensionless"
        } else {
            "derived dimension"
        })
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dims(spelling: &str) -> Dims {
        resolve(spelling).unwrap().1
    }

    fn close(left: f64, right: f64) -> bool {
        (left - right).abs() <= 1e-12 * left.abs().max(right.abs())
    }

    #[test]
    fn symbols_are_unique() {
        for (index, unit) in UNITS.iter().enumerate() {
            assert!(UNITS[..index]
                .iter()
                .all(|other| other.symbol != unit.symbol));
        }
        for (index, prefix) in PREFIXES.iter().enumerate() {
            assert!(PREFIXES[..index]
                .iter()
                .all(|other| other.symbol != prefix.symbol));
        }
    }

    /// Every prefix × prefixable unit spelling resolves to exactly that
    /// pair: no split is ambiguous and no exact symbol shadows a prefixed one.
    #[test]
    fn every_prefixed_spelling_resolves_to_its_own_split() {
        let mut count = 0;
        for prefix in PREFIXES {
            for unit in UNITS.iter().filter(|unit| unit.prefixable) {
                let spelling = format!("{}{}", prefix.symbol, unit.symbol);
                let found = symbol(&spelling).unwrap_or_else(|e| panic!("{spelling}: {e}"));
                assert_eq!(found.prefix, Some(prefix), "{spelling}");
                assert_eq!(found.unit, unit, "{spelling}");
                count += 1;
            }
        }
        assert_eq!(
            count,
            PREFIXES.len() * UNITS.iter().filter(|u| u.prefixable).count()
        );
    }

    #[test]
    fn non_prefixable_units_reject_prefixes() {
        for spelling in ["kmin", "mh", "kday", "mangstrom", "matm", "kÅ"] {
            assert!(
                matches!(symbol(spelling), Err(UnitError::Unknown(_))),
                "{spelling}"
            );
        }
    }

    /// The disambiguation table (module docs): exact symbol first, then one
    /// prefix + unit.
    #[test]
    fn ambiguous_spellings_follow_the_documented_rule() {
        let cases: &[(&str, Option<&str>, &str, f64)] = &[
            ("m", None, "m", 1.0),
            ("M", None, "M", 1e3),
            ("mM", Some("m"), "M", 1.0),
            ("Mm", Some("M"), "m", 1e6),
            ("mm", Some("m"), "m", 1e-3),
            ("MM", Some("M"), "M", 1e9),
            ("ms", Some("m"), "s", 1e-3),
            ("mS", Some("m"), "S", 1e-3),
            ("Ms", Some("M"), "s", 1e6),
            ("min", None, "min", 60.0),
            ("mol", None, "mol", 1.0),
            ("mmol", Some("m"), "mol", 1e-3),
            ("cd", None, "cd", 1.0),
            ("Pa", None, "Pa", 1.0),
            ("mPa", Some("m"), "Pa", 1e-3),
            ("PPa", Some("P"), "Pa", 1e15),
            ("h", None, "h", 3600.0),
            ("hPa", Some("h"), "Pa", 100.0),
            ("T", None, "T", 1.0),
            ("TT", Some("T"), "T", 1e12),
            ("Da", None, "Da", 1.660_539_066_60e-27),
            ("kDa", Some("k"), "Da", 1.660_539_066_60e-24),
            ("dam", Some("da"), "m", 10.0),
            ("dm", Some("d"), "m", 0.1),
            ("day", None, "day", 86_400.0),
            ("kg", Some("k"), "g", 1.0),
            ("uM", Some("u"), "M", 1e-3),
            ("µM", Some("µ"), "M", 1e-3),
            ("μm", Some("μ"), "m", 1e-6),
            ("nm", Some("n"), "m", 1e-9),
            ("pS", Some("p"), "S", 1e-12),
            ("pF", Some("p"), "F", 1e-12),
            ("fA", Some("f"), "A", 1e-15),
            ("mV", Some("m"), "V", 1e-3),
            ("kcal", Some("k"), "cal", 4184.0),
            ("meV", Some("m"), "eV", 1.602_176_634e-22),
            ("mL", Some("m"), "L", 1e-6),
            ("kΩ", Some("k"), "Ω", 1e3),
            ("Å", None, "Å", 1e-10),
            ("angstrom", None, "angstrom", 1e-10),
            ("atm", None, "atm", 101_325.0),
            ("mbar", Some("m"), "bar", 100.0),
        ];
        for &(spelling, prefix, unit, scale) in cases {
            let found = symbol(spelling).unwrap_or_else(|e| panic!("{spelling}: {e}"));
            assert_eq!(found.prefix.map(|p| p.symbol), prefix, "{spelling}");
            assert_eq!(found.unit.symbol, unit, "{spelling}");
            assert!(
                close(found.scale(), scale),
                "{spelling}: {} vs {scale}",
                found.scale()
            );
        }
        assert_eq!(symbol("kg").unwrap().scale(), 1.0);
    }

    #[test]
    fn unknown_and_affine_spellings_are_rejected() {
        for spelling in ["furlong", "x", "kk", "mmm", "Kg", "sec", "d", "l"] {
            assert!(
                matches!(symbol(spelling), Err(UnitError::Unknown(_))),
                "{spelling}"
            );
        }
        for spelling in ["degC", "°C", "degF", "celsius"] {
            assert!(
                matches!(symbol(spelling), Err(UnitError::Affine(_))),
                "{spelling}"
            );
            assert!(resolve(spelling)
                .unwrap_err()
                .to_string()
                .contains("celsius("));
        }
    }

    #[test]
    fn literal_suffixes_take_one_symbol_and_an_optional_integer_power() {
        assert_eq!(literal_unit("nm").unwrap().1, LENGTH);
        let (scale, d) = literal_unit("s^2").unwrap();
        assert_eq!((scale, d), (1.0, [0, 0, 2, 0, 0, 0, 0]));
        assert_eq!(literal_unit("s^-1").unwrap().1, FREQUENCY);
        let (scale, d) = literal_unit("um^2").unwrap();
        assert!(close(scale, 1e-12));
        assert_eq!(d, [2, 0, 0, 0, 0, 0, 0]);
        assert!(literal_unit("m/s").is_err());
        assert!(literal_unit("s^").is_err());
        assert!(literal_unit("s^x").is_err());
        assert!(matches!(literal_unit("s^99"), Err(UnitError::Resource(_))));
    }

    #[test]
    fn unit_expressions_parse() {
        assert_eq!(dims("m^2/s"), [2, 0, -1, 0, 0, 0, 0]);
        let (scale, d) = resolve("um^2/s").unwrap();
        assert!(close(scale, 1e-12));
        assert_eq!(d, [2, 0, -1, 0, 0, 0, 0]);
        let (scale, d) = resolve("M^-1*s^-1").unwrap();
        assert!(close(scale, 1e-3));
        assert_eq!(d, [3, 0, -1, 0, 0, -1, 0]);
        assert_eq!(dims("J/mol/K"), dims("J/(mol*K)"));
        assert_eq!(dims("J/(mol*K)"), [2, 1, -2, 0, -1, -1, 0]);
        assert_eq!(dims("kg m^2 / s^2"), ENERGY);
        assert_eq!(dims("kg·m^2·s^-2"), ENERGY);
        assert_eq!(dims("N*m"), ENERGY);
        assert_eq!(dims("1/s"), FREQUENCY);
        assert_eq!(dims("1"), DIMENSIONLESS);
        assert_eq!(dims("mPa*s"), [-1, 1, -1, 0, 0, 0, 0]);
        assert_eq!(dims("kcal/mol"), [2, 1, -2, 0, 0, -1, 0]);
        let (scale, _) = resolve("kcal/mol").unwrap();
        assert!(close(scale, 4184.0));
        assert_eq!(dims("((m))^2"), [2, 0, 0, 0, 0, 0, 0]);
        assert_eq!(dims("m*s^-2"), [1, 0, -2, 0, 0, 0, 0]);
        assert_eq!(dims("ms"), TIME);
    }

    #[test]
    fn malformed_unit_expressions_are_typed_errors() {
        for spelling in [
            "", "m/", "*m", "m^", "(m", "m)", "m^1.5", "m//s", "m+s", "2m",
        ] {
            assert!(
                matches!(
                    resolve(spelling),
                    Err(UnitError::Syntax(_) | UnitError::Unknown(_))
                ),
                "{spelling}: {:?}",
                resolve(spelling)
            );
        }
        assert!(matches!(resolve("furlong/s"), Err(UnitError::Unknown(_))));
        assert!(matches!(
            resolve(&"m*".repeat(40)),
            Err(UnitError::Resource(_) | UnitError::Syntax(_))
        ));
        assert!(matches!(
            resolve(&"(".repeat(20)),
            Err(UnitError::Resource(_))
        ));
        assert!(matches!(
            resolve("Qm^64*Qm^64"),
            Err(UnitError::Resource(_))
        ));
    }

    #[test]
    fn canonical_spellings_are_readable_and_round_trip() {
        let cases: &[(&str, &str)] = &[
            ("m/s^2", "m/s^2"),
            ("m^2/s", "m^2/s"),
            ("M", "mol/m^3"),
            ("J/(mol*K)", "J/(K*mol)"),
            ("mPa*s", "Pa*s"),
            ("F/m", "F/m"),
            ("1/s", "1/s"),
            ("Hz", "1/s"),
            ("kg*m^2/s^2", "J"),
            ("kcal/mol", "J/mol"),
            ("M^-1*s^-1", "m^3/(s*mol)"),
            ("kg", "kg"),
            ("1/mol", "1/mol"),
        ];
        for &(input, expected) in cases {
            let d = dims(input);
            let spelling = canonical_unit(d);
            assert_eq!(spelling, expected, "{input}");
            assert_eq!(resolve(&spelling).unwrap(), (1.0, d), "{input}");
        }
        assert_eq!(canonical_unit(DIMENSIONLESS), "1");
    }

    #[test]
    fn display_uses_the_carried_unit_or_a_readable_default() {
        assert_eq!(display(2.5e-9, LENGTH, Some("nm")), "2.5 nm");
        assert_eq!(display(5e-3 * 1e3, CONCENTRATION, Some("mM")), "5 mM");
        assert_eq!(display(-0.07, VOLTAGE, Some("mV")), "-70 mV");
        assert_eq!(display(310.0, TEMPERATURE, None), "310 K");
        assert_eq!(
            display(2.16e-10, [2, 0, -1, 0, 0, 0, 0], None),
            "2.16e-10 m^2/s"
        );
        assert_eq!(display(0.25, TIME, None), "250 ms");
        assert_eq!(display(90.0, TIME, None), "90 s");
        assert_eq!(display(300.0, TIME, None), "5 min");
        assert_eq!(display(7_200.0, TIME, None), "2 h");
        assert_eq!(display(1.5, TIME, None), "1.5 s");
        assert_eq!(display(0.3, TIME, None), "300 ms");
        assert_eq!(display(2e-8, TIME, None), "20 ns");
        assert_eq!(display(0.0, TIME, None), "0 s");
        assert_eq!(display(-0.5, TIME, None), "-500 ms");
        assert_eq!(display(0.25, TIME, Some("s")), "0.25 s");
        assert_eq!(display(2.0, [1, 0, -2, 0, 0, 0, 0], None), "2 m/s^2");
    }

    #[test]
    fn dimensions_have_readable_descriptions() {
        assert_eq!(describe_dims(LENGTH), "length (m)");
        assert_eq!(describe_dims(TIME), "time (s)");
        assert_eq!(describe_dims(CONCENTRATION), "concentration (mol/m^3)");
        assert_eq!(describe_dims([2, 0, -1, 0, 0, 0, 0]), "diffusivity (m^2/s)");
        assert_eq!(describe_dims([1, 1, 1, 0, 0, 0, 0]), "dimension m*kg*s");
        assert_eq!(describe("nm").unwrap(), "nm — nanometre = 1e-9 m (length)");
        assert_eq!(
            describe("mM").unwrap(),
            "mM — millimolar (mol/L) = 1 mol/m^3 (concentration)"
        );
        assert!(describe("furlong").is_none());
    }

    #[test]
    fn constants_are_codata_2018() {
        let expect: &[(&str, f64, &str)] = &[
            ("c_light", 299_792_458.0, "m/s"),
            ("h_planck", 6.626_070_15e-34, "J*s"),
            (
                "hbar",
                6.626_070_15e-34 / (2.0 * std::f64::consts::PI),
                "J*s",
            ),
            ("e_charge", 1.602_176_634e-19, "C"),
            ("k_B", 1.380_649e-23, "J/K"),
            ("N_A", 6.022_140_76e23, "1/mol"),
            ("R", 6.022_140_76e23 * 1.380_649e-23, "J/(mol*K)"),
            ("F_faraday", 6.022_140_76e23 * 1.602_176_634e-19, "C/mol"),
            ("epsilon_0", 8.854_187_812_8e-12, "F/m"),
            ("mu_0", 1.256_637_062_12e-6, "N/A^2"),
            ("G_newton", 6.674_30e-11, "m^3/(kg*s^2)"),
            ("m_e", 9.109_383_701_5e-31, "kg"),
            ("m_p", 1.672_621_923_69e-27, "kg"),
            ("m_u", 1.660_539_066_60e-27, "kg"),
            ("g_n", 9.806_65, "m/s^2"),
        ];
        assert_eq!(CONSTANTS.len(), expect.len());
        for &(name, value, unit) in expect {
            let constant = constant_named(name).unwrap();
            assert_eq!(constant.value_si, value, "{name}");
            assert_eq!(constant.unit, unit, "{name}");
            assert_eq!(resolve(unit).unwrap(), (1.0, constant.dims), "{name}");
        }
        // Derived exact constants agree with their definitions.
        let k_b = constant_named("k_B").unwrap().value_si;
        let n_a = constant_named("N_A").unwrap().value_si;
        let e = constant_named("e_charge").unwrap().value_si;
        assert_eq!(constant_named("R").unwrap().value_si, n_a * k_b);
        assert_eq!(constant_named("F_faraday").unwrap().value_si, n_a * e);
        let h = constant_named("h_planck").unwrap().value_si;
        assert_eq!(
            constant_named("hbar").unwrap().value_si,
            h / (2.0 * std::f64::consts::PI)
        );
        assert_eq!(
            constant_named("m_u").unwrap().value_si,
            symbol("Da").unwrap().scale()
        );
    }

    #[test]
    fn exact_constants_carry_full_codata_precision() {
        let rel = |name: &str, expected: f64| {
            let value = constant_named(name).unwrap().value_si;
            assert!(
                ((value - expected) / expected).abs() < 4.0 * f64::EPSILON,
                "{name}: {value:e}"
            );
        };
        rel("R", 8.314_462_618_153_24);
        rel("F_faraday", 96_485.332_123_310_018_4);
        rel("hbar", 1.054_571_817_646_156_5e-34);
    }

    #[test]
    fn remaining_si_derived_units_resolve_and_never_print() {
        for (spelling, unit_dims) in [
            ("sr", DIMENSIONLESS),
            ("lm", LUMINOSITY),
            ("lx", [-2, 0, 0, 0, 0, 0, 1]),
            ("Bq", FREQUENCY),
            ("Gy", [2, 0, -2, 0, 0, 0, 0]),
            ("Sv", [2, 0, -2, 0, 0, 0, 0]),
            ("kat", [0, 0, -1, 0, 0, 1, 0]),
        ] {
            assert_eq!(resolve(spelling).unwrap(), (1.0, unit_dims), "{spelling}");
        }
        assert_eq!(resolve("mGy").unwrap().0, 1e-3);
        assert_eq!(canonical_unit(FREQUENCY), "1/s");
        assert_eq!(canonical_unit(LUMINOSITY), "cd");
        assert_eq!(canonical_unit([2, 0, -2, 0, 0, 0, 0]), "m^2/s^2");
        assert_eq!(canonical_unit([0, 0, -1, 0, 0, 1, 0]), "mol/s");
    }

    #[test]
    fn extreme_dimension_exponents_display_without_overflow() {
        for exponent in [i16::MIN, i16::MIN + 1, i16::MAX] {
            for index in 0..7 {
                let mut extreme = DIMENSIONLESS;
                extreme[index] = exponent;
                assert!(!canonical_unit(extreme).is_empty());
                assert!(!describe_dims(extreme).is_empty());
            }
        }
        let bound = [MAX_EXPONENT, -MAX_EXPONENT, 0, 0, 0, 0, 0];
        assert_eq!(resolve(&canonical_unit(bound)).unwrap().1, bound);
        assert!(matches!(
            scale_dims(LENGTH, MAX_EXPONENT + 1),
            Err(UnitError::Resource(_))
        ));
        assert!(matches!(
            add_dims(bound, LENGTH),
            Err(UnitError::Resource(_))
        ));
    }
}
