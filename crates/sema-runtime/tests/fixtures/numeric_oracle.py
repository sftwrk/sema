"""Pinned-CPython differential oracle for the Sema W2 numeric release gate.

Companion of `sema/crates/sema-runtime/tests/numeric_release_gate.rs`. The Rust
test spawns exactly ONE instance of this script (JSON-lines batch protocol) and
compares chunked case digests against one batched Sema session per engine.

Protocol (all JSON lines, UTF-8, one object per line):
  stdin line 1   {"total": N, "chunk": C, "seed": "<hex u64>"}
  stdin per case {"i": k, "lane": "...", "op": "...",
                  "r1": "<dec u64>", "r2": "...", "r3": "...", "r4": "..."}
  stdout line 1  {"version": "<sys.version>", "executable": "<sys.executable>"}
  stdout per case{"i": k, "e": "<dec case-fold>", "cls": "ok|<parity-class>",
                  "a": "<repr>", "b": "<repr>", "r": "<repr>"}
  stdout final   {"done": N, "digests": ["<dec>", ...]}

The oracle re-derives the shared splitmix64 draw stream from the seed and
asserts the transmitted draws match (cross-checking the Rust generator), builds
operands from the shared spec, evaluates them with CPython `int` / `fractions.
Fraction` semantics, and encodes results into the shared 2^61-1 folding domain.

Integers are echoed as full decimal only up to 133 bits; larger integers are
echoed as `int:<bit_length>b`, so no oversized decimal serialization is ever
attempted and CPython's default int-to-str digit limit is never raised.

Resource-limit parity is deliberate, not native: CPython bignums have no upper
bound, so this oracle models Sema's documented exact-integer resource ceiling
(`MAX_EXACT_INTEGER_BITS = 16384`, PRODUCTION-READINESS.md `W2`) and emits
parity class 102 (resource) exactly where the Sema runtime must raise a typed
`ResourceLimit`:
  *  : product magnitude bit-length > 16384
  << : a != 0 and a.bit_length() + shift > 16384    (a == 0 stays 0)
  ** : base not in {0, 1, -1}, exp > 0, and
       (base.bit_length() - 1) * exp + 1 > 16384 (Sema's pre-check), else the
       computed magnitude bit-length > 16384 (Sema's post-check)
Native CPython typed failures map to the shared parity classes:
  ZeroDivisionError -> 101 (Sema DivisionByZero)
  <ceiling model>   -> 102 (Sema ResourceLimit)
  OverflowError     -> 103 (Sema OverflowError, e.g. int/int quotient > f64)
  ValueError        -> 104 (Sema ValueError, e.g. negative shift count)

No silent fallback: a case this oracle cannot classify raises, the process
exits nonzero, and the gate fails loudly.
"""

import json
import sys
from fractions import Fraction

SEED = 0x53454D4157324731  # "SEMA" "W2G1"
GAMMA = 0x9E3779B97F4A7C15
MIX1 = 0xBF58476D1CE4E5B9
MIX2 = 0x94D049BB133111EB
MASK = (1 << 64) - 1
M = (1 << 61) - 1
BITS_CEILING = 16384

TOTAL = 50_000
CHUNK = 1_000
L_INT_END = 24_000
L_DIVMOD_END = 34_000
L_QQ_END = 44_000
L_TRUEDIV_END = 47_000
L_NEGEXP_END = 48_000
L_ERRZ_END = 49_000

OPS_INT = ["+", "-", "*", "//", "%", "&", "|", "^", "<<", ">>", "**",
           "<", "<=", ">", ">=", "==", "!="]
OPS_QQ = ["+", "-", "*", "/", "//", "%", "**", "ctor",
          "<", "<=", "==", "!=", ">", ">="]


def mix(z):
    z ^= z >> 30
    z = (z * MIX1) & MASK
    z ^= z >> 27
    z = (z * MIX2) & MASK
    return z ^ (z >> 31)


def draw(j):
    return mix((SEED + (j + 1) * GAMMA) & MASK)


def signed64(d):
    return d - (1 << 64) if d >= (1 << 63) else d


def build_int(r1, r2, cap):
    """Shared operand spec. cap: 0=full(<=8001 bits) 1=medium(<=301) 2=word."""
    c = r1 % 6
    if cap == 1 and c == 5:
        c = 4
    if cap == 2 and c >= 4:
        c = 3
    d = r2
    if c == 0:
        return (d % 129) - 64
    if c == 3:
        return signed64(d)
    if c == 1:
        v = (1 << 53) + ((d % 129) - 64)
    elif c == 2:
        v = (1 << 63) + ((d % 129) - 64)
    elif c == 4:
        v = (1 << (64 + (d % 237))) + ((r1 >> 16) % 1000003)
    else:
        v = (1 << (1000 + (d % 7001))) + ((r1 >> 16) % 1000003)
    if (r1 >> 8) & 1:
        v = -v
    return v


def emod(x):
    return x % M


def enc_i(v):
    return (emod(v) * 2 + 3) % M


def enc_b(v):
    return 10 if v else 5


def enc_q(fr):
    return (emod(fr.numerator) * 7 + emod(fr.denominator) * 11 + 13) % M


def enc_f(v):
    p, q = v.as_integer_ratio()
    return (emod(p) * 17 + emod(q) * 19 + 23) % M


def enc_e(code):
    return (code * 29 + 31) % M


def enc_pair(x, y):
    return (x * 37 + y * 41 + 43) % M


def fold_case(i, ae, be, re_):
    return (ae * 47 + be * 53 + re_ * 59 + (i + 1)) % M


def fmt_int(v):
    if v.bit_length() <= 133:
        return str(v)
    return "int:%db" % v.bit_length()


def fmt(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, int):
        return fmt_int(v)
    if isinstance(v, Fraction):
        return "%s/%s" % (fmt_int(v.numerator), fmt_int(v.denominator))
    if isinstance(v, float):
        return repr(v)
    return str(v)


def assert_hot(v):
    """Hot lanes stay under the Sema ceiling by construction."""
    if isinstance(v, int) and not isinstance(v, bool):
        assert v.bit_length() <= BITS_CEILING, "hot-lane spec violation"
    return v


def case_int(i, r1, r2, r3, r4):
    op = i % 17
    if op == 8:
        a = build_int(r1, r2, 2)
        b = r3 % 15873
    elif op == 9:
        a = build_int(r1, r2, 0)
        b = r3 % 20000
    elif op == 10:
        a = build_int(r1, r2, 1)
        b = r3 % 65 if -(1 << 64) < a < (1 << 64) else r3 % 54
    else:
        a = build_int(r1, r2, 0)
        b = build_int(r3, r4, 0)
        if op in (3, 4) and b == 0:
            b = 1
    if op == 0:
        r = assert_hot(a + b)
    elif op == 1:
        r = assert_hot(a - b)
    elif op == 2:
        r = assert_hot(a * b)
    elif op == 3:
        r = a // b
    elif op == 4:
        r = a % b
    elif op == 5:
        r = a & b
    elif op == 6:
        r = a | b
    elif op == 7:
        r = a ^ b
    elif op == 8:
        r = assert_hot(a << b)
    elif op == 9:
        r = a >> b
    elif op == 10:
        r = assert_hot(a ** b)
    elif op == 11:
        r = a < b
    elif op == 12:
        r = a <= b
    elif op == 13:
        r = a > b
    elif op == 14:
        r = a >= b
    elif op == 15:
        r = a == b
    else:
        r = a != b
    res = enc_b(r) if isinstance(r, bool) else enc_i(r)
    return enc_i(a), enc_i(b), res, "ok", fmt(a), fmt(b), fmt(r)


def case_divmod(i, r1, r2, r3, r4):
    a = build_int(r1, r2, 0)
    b = build_int(r3, r4, 0)
    if b == 0:
        b = 1
    q, rr = divmod(a, b)
    identity = a == q * b + rr
    assert identity, "CPython divmod identity failed"
    res = enc_pair(enc_pair(enc_i(q), enc_i(rr)), enc_b(identity))
    return (enc_i(a), enc_i(b), res, "ok", fmt(a), fmt(b),
            "(%s, %s)" % (fmt(q), fmt(rr)))


def case_qq(i, r1, r2, r3, r4):
    op = i % 14
    pat = (i // 14) % 3
    an = signed64(r1)
    ad = 1 + (r2 % 4294967296)
    bn = signed64(r3)
    bd = 1 + (r4 % 4294967296)
    if op == 6:  # ** with integer exponent over a QQ base
        if an == 0:
            an = 1
        base = Fraction(an, ad)
        e = (r3 % 41) - 8
        r = base ** e
        return enc_q(base), enc_i(e), enc_q(r), "ok", fmt(base), fmt(e), fmt(r)
    if op == 7:  # constructor canonicalization with a signed denominator
        sd = signed64(r3)
        if sd == 0:
            sd = 1
        r = Fraction(an, sd)
        return enc_i(an), enc_i(sd), enc_q(r), "ok", fmt(an), fmt(sd), fmt(r)
    if op in (3, 4, 5) and bn == 0:
        bn = 1
    if pat == 0:
        x, y = Fraction(an, ad), Fraction(bn, bd)
    elif pat == 1:
        x, y = Fraction(an, ad), bn
    else:
        x, y = an, Fraction(bn, bd)
    if op == 0:
        r = x + y
    elif op == 1:
        r = x - y
    elif op == 2:
        r = x * y
    elif op == 3:
        r = x / y
    elif op == 4:
        r = x // y
    elif op == 5:
        r = x % y
    elif op == 8:
        r = x < y
    elif op == 9:
        r = x <= y
    elif op == 10:
        r = x == y
    elif op == 11:
        r = x != y
    elif op == 12:
        r = x > y
    else:
        r = x >= y
    if isinstance(r, bool):
        res = enc_b(r)
    elif isinstance(r, Fraction):
        res = enc_q(r)
    else:
        res = enc_i(r)  # Fraction // Fraction -> int, matching Sema
    ea = enc_q(x) if isinstance(x, Fraction) else enc_i(x)
    eb = enc_q(y) if isinstance(y, Fraction) else enc_i(y)
    return ea, eb, res, "ok", fmt(x), fmt(y), fmt(r)


def case_truediv(i, r1, r2, r3, r4):
    a = build_int(r1, r2, 1)
    b = build_int(r3, r4, 1)
    if b == 0:
        b = 1
    r = a / b
    return enc_i(a), enc_i(b), enc_f(r), "ok", fmt(a), fmt(b), fmt(r)


def case_negexp(i, r1, r2, r3, r4):
    a = 1 + (r2 % 4096)
    if (r1 >> 8) & 1:
        a = -a
    e = -(1 + (r4 % 6))
    r = a ** e
    return enc_i(a), enc_i(e), enc_f(r), "ok", fmt(a), fmt(e), fmt(r)


def case_errz(i, r1, r2, r3, r4):
    sub = i % 5
    if sub == 3:
        av = signed64(r2)
        try:
            Fraction(av, 0)
            raise AssertionError("Fraction(a, 0) did not raise")
        except ZeroDivisionError:
            return (enc_i(av), enc_i(0), enc_e(101), "101",
                    fmt(av), "0", "ZeroDivisionError")
    if sub == 4:
        d = 1 + (r2 % 4294967296)
        e = -(1 + (r4 % 8))
        base = Fraction(0, d)
        try:
            base ** e
            raise AssertionError("Fraction(0, d) ** -k did not raise")
        except ZeroDivisionError:
            return (enc_q(base), enc_i(e), enc_e(101), "101",
                    fmt(base), fmt(e), "ZeroDivisionError")
    a = build_int(r1, r2, 0)
    try:
        if sub == 0:
            a // 0
        elif sub == 1:
            a % 0
        else:
            a / 0
        raise AssertionError("division by zero did not raise")
    except ZeroDivisionError:
        return (enc_i(a), enc_i(0), enc_e(101), "101",
                fmt(a), "0", "ZeroDivisionError")


def case_errr(i, r1, r2, r3, r4):
    sub = i % 5
    if sub == 0:  # product straddles the 16384-bit ceiling
        a = (1 << (8000 + (r2 % 601))) + ((r1 >> 16) % 1000003)
        b = (1 << (8000 + (r4 % 601))) + ((r3 >> 16) % 1000003)
        r = a * b
        if r.bit_length() > BITS_CEILING:
            return (enc_i(a), enc_i(b), enc_e(102), "102",
                    fmt(a), fmt(b), "ResourceLimit")
        return enc_i(a), enc_i(b), enc_i(r), "ok", fmt(a), fmt(b), fmt(r)
    if sub == 1:  # left shift straddles the ceiling
        a = signed64(r2)
        s = 16250 + (r4 % 301)
        if a == 0:
            r = 0
        elif a.bit_length() + s > BITS_CEILING:
            return (enc_i(a), enc_i(s), enc_e(102), "102",
                    fmt(a), str(s), "ResourceLimit")
        else:
            r = a << s
        return enc_i(a), enc_i(s), enc_i(r), "ok", fmt(a), str(s), fmt(r)
    if sub == 2:  # power pre-check always over the ceiling
        a = (1 << (65 + (r2 % 236))) + ((r1 >> 16) % 1000003)
        if (r1 >> 8) & 1:
            a = -a
        e = 2000 + (r4 % 6000)
        minimum = (a.bit_length() - 1) * e + 1
        assert minimum > BITS_CEILING, "pow error-lane spec violation"
        return (enc_i(a), enc_i(e), enc_e(102), "102",
                fmt(a), str(e), "ResourceLimit")
    if sub == 3:  # int/int quotient outside finite f64
        a = (1 << (1200 + (r2 % 201))) + ((r1 >> 16) % 1000003)
        if (r1 >> 8) & 1:
            a = -a
        b = signed64(r4)
        if b == 0:
            b = 1
        try:
            a / b
            raise AssertionError("oversized quotient did not raise")
        except OverflowError:
            return (enc_i(a), enc_i(b), enc_e(103), "103",
                    fmt(a), fmt(b), "OverflowError")
    a = signed64(r2)  # sub == 4: negative shift count
    s = -(1 + (r4 % 64))
    try:
        a << s
        raise AssertionError("negative shift did not raise")
    except ValueError:
        return (enc_i(a), enc_i(s), enc_e(104), "104",
                fmt(a), str(s), "ValueError")


def lane_of(i):
    if i < L_INT_END:
        return "int", OPS_INT[i % 17]
    if i < L_DIVMOD_END:
        return "divmod", "divmod"
    if i < L_QQ_END:
        return "qq", OPS_QQ[i % 14]
    if i < L_TRUEDIV_END:
        return "truediv", "/"
    if i < L_NEGEXP_END:
        return "negexp", "**"
    if i < L_ERRZ_END:
        return "errz", str(i % 5)
    return "errr", str(i % 5)


def run_case(i, r1, r2, r3, r4):
    if i < L_INT_END:
        return case_int(i, r1, r2, r3, r4)
    if i < L_DIVMOD_END:
        return case_divmod(i, r1, r2, r3, r4)
    if i < L_QQ_END:
        return case_qq(i, r1, r2, r3, r4)
    if i < L_TRUEDIV_END:
        return case_truediv(i, r1, r2, r3, r4)
    if i < L_NEGEXP_END:
        return case_negexp(i, r1, r2, r3, r4)
    if i < L_ERRZ_END:
        return case_errz(i, r1, r2, r3, r4)
    return case_errr(i, r1, r2, r3, r4)


def emit(obj):
    sys.stdout.write(json.dumps(obj, separators=(",", ":")) + "\n")


def main():
    stdin = sys.stdin
    config = json.loads(stdin.readline())
    assert config["total"] == TOTAL and config["chunk"] == CHUNK
    assert int(config["seed"], 16) == SEED, "seed mismatch with Rust driver"
    emit({"version": sys.version, "executable": sys.executable})
    digests = []
    dg = 0
    expect = 0
    for line in stdin:
        case = json.loads(line)
        i = case["i"]
        assert i == expect, "case stream out of order"
        expect += 1
        r1, r2, r3, r4 = (draw(4 * i), draw(4 * i + 1),
                          draw(4 * i + 2), draw(4 * i + 3))
        assert (int(case["r1"]), int(case["r2"]),
                int(case["r3"]), int(case["r4"])) == (r1, r2, r3, r4), \
            "draw stream mismatch with Rust driver"
        lane, op = lane_of(i)
        assert case["lane"] == lane and case["op"] == op, "schedule mismatch"
        ae, be, res, cls, fa, fb, fr = run_case(i, r1, r2, r3, r4)
        e = fold_case(i, ae, be, res)
        dg = (dg * 61 + e + 1) % M
        if (i + 1) % CHUNK == 0:
            digests.append(str(dg))
            dg = 0
        for text in (fa, fb, fr):
            assert '"' not in text and "\\" not in text, "echo must stay plain"
        emit({"i": i, "e": str(e), "cls": cls, "a": fa, "b": fb, "r": fr})
    assert expect == TOTAL, "case stream truncated"
    emit({"done": expect, "digests": digests})
    sys.stdout.flush()


if __name__ == "__main__":
    main()
