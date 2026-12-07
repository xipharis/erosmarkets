#!/usr/bin/env python3
"""Generate the eros-engine program's IDL-visible mirrors of the eros-risk events and errors.

`eros_risk::Event` (with `eros_book::BookEvent` flattened into it) becomes the Borsh enum
`EngineEvent`, with the same variant names, field names and field order (SD-18). Wide integers
become 32-byte little-endian arrays (two's complement for I256); addresses become `Pubkey`;
book enums become their `u8` codes. Every error name `RiskError::name()` can return becomes a
variant of the Anchor `#[error_code] EngineError`, after the program's own errors, so a failing
instruction reports the Solidity error name.

    python3 solana/scripts/gen_engine_bindings.py          # write
    python3 solana/scripts/gen_engine_bindings.py --check  # fail if the committed file is stale
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EVENT_RS = ROOT / "crates/eros-risk/src/event.rs"
BOOK_RS = ROOT / "crates/eros-book/src/types.rs"
ERROR_RS = ROOT / "crates/eros-risk/src/error.rs"
OUT = ROOT / "programs/eros-engine/src/generated.rs"

# Errors raised by the program layer itself (account plumbing, factory), before the engine's.
PROGRAM_ERRORS = [
    ("Unauthorized", "the signer is not the required authority"),
    ("InvalidDependency", "a global dependency is missing or malformed"),
    ("InvalidListing", "the listing does not match this deployment"),
    ("MarketExists", "the market already exists"),
    ("ListingHashMismatch", "the listing hash does not match"),
    ("DeploymentFailed", "the market's accounts are not initialised"),
    ("BadAccount", "an account has the wrong owner, size, address or discriminator"),
    ("DuplicateAccount", "the same account was passed twice"),
    ("BadMint", "the token account has the wrong mint or decimals"),
    ("MissingVaultAccount", "an owner's vault account was not supplied"),
    ("BadCapacity", "the requested capacity is out of range"),
    ("EventBufferFull", "too many events in one instruction"),
    ("BadSignatureInstruction", "the ed25519 verification instruction is missing or malformed"),
    ("BadArgument", "an instruction argument is out of range"),
    ("InvalidBounds", "the batch bounds are out of range"),
    ("StaleSnapshot", "the expected epoch, work or cursor is not the market's"),
    ("InvalidProgress", "the batch did not progress as the sweep requires"),
    ("Unknown", "an engine error with no program error code (a generator bug)"),
]

TYPE_MAP = {
    "Addr": "Pubkey",
    "U256": "[u8; 32]",
    "I256": "[u8; 32]",
    "[u8; 32]": "[u8; 32]",
    "CancelReason": "u8",
    "RejectCode": "u8",
}
PLAIN = {"u8", "u16", "u32", "u64", "u128", "i128", "bool"}


def strip_comments(s):
    return re.sub(r"//[^\n]*", "", s)


def parse_enum(src, name):
    body = strip_comments(src)
    m = re.search(r"pub enum %s\s*\{" % re.escape(name), body)
    assert m, name
    i, depth = m.end(), 1
    j = i
    while depth:
        depth += {"{": 1, "}": -1}.get(body[j], 0)
        j += 1
    inner = body[i : j - 1]
    out = []
    for vm in re.finditer(r"(\w+)\s*(\{([^}]*)\}|\(([^)]*)\))?\s*,", inner):
        vname, fields_s, tuple_s = vm.group(1), vm.group(3), vm.group(4)
        if tuple_s is not None:
            out.append((vname, ("tuple", tuple_s.strip())))
            continue
        fields = []
        for fm in re.finditer(r"(\w+)\s*:\s*([^,]+?)\s*(,|$)", (fields_s or "").strip()):
            fields.append((fm.group(1), fm.group(2).strip()))
        out.append((vname, fields))
    return out


def rust_ty(t):
    if t in PLAIN:
        return t
    return TYPE_MAP[t]


def conv(field, t):
    if t in PLAIN or t == "[u8; 32]":
        return f"*{field}"
    return {
        "Addr": f"Pubkey::new_from_array(*{field})",
        "U256": f"{field}.to_le_bytes()",
        "I256": f"{field}.to_le_bytes()",
        "CancelReason": f"*{field} as u8",
        "RejectCode": f"*{field} as u8",
    }[t]


def error_names(src):
    body = src[src.index("pub fn name(&self)") :]
    names = []
    for m in re.finditer(r'=>\s*"(\w+)"', body):
        if m.group(1) not in names:
            names.append(m.group(1))
    return names


def math_names():
    src = (ROOT / "crates/eros-math/src").glob("**/*.rs")
    for p in src:
        s = p.read_text()
        if "pub enum MathError" in s:
            return [v for v, _ in parse_enum(s, "MathError")]
    raise SystemExit("MathError not found")


def missing_names(error_src, book_src, math_src):
    """Variants of RiskError, BookError and MathError with no `=> "Name"` arm the generator
    can read. Each one would fall through `by_name` to `Unknown`, so the generator refuses."""
    missing = []

    def arms(fn_src, prefix):
        found = set()
        for m in re.finditer(r"((?:%s::\w+(?:\([^)]*\))?\s*\|?\s*)+)=>\s*\"\w+\"" % prefix, fn_src):
            found.update(re.findall(r"%s::(\w+)" % prefix, m.group(1)))
        return found

    def body(src, start, end):
        i = src.index(start)
        j = src.index(end, i) if end else len(src)
        return src[i:j]

    risk_fn = body(error_src, "pub fn name(&self)", "fn math_name")
    book_fn = body(error_src, "pub fn book_name", "pub fn from_book")
    math_fn = body(error_src, "fn math_name", "pub fn book_name")
    got = arms(risk_fn, "RiskError")
    for v, _ in parse_enum(error_src, "RiskError"):
        if v not in ("Book", "Math") and v not in got:
            missing.append("RiskError::" + v)
    got = arms(book_fn, "B")
    for v, _ in parse_enum(book_src, "BookError<E>"):
        if v != "Risk" and v not in got:
            missing.append("BookError::" + v)
    got = arms(math_fn, "MathError")
    for v, _ in parse_enum(math_src, "MathError"):
        if v not in got:
            missing.append("MathError::" + v)
    return missing


def math_source():
    for p in (ROOT / "crates/eros-math/src").glob("**/*.rs"):
        s = p.read_text()
        if "pub enum MathError" in s:
            return s
    raise SystemExit("MathError not found")


def generate():
    miss = missing_names(ERROR_RS.read_text(), BOOK_RS.read_text(), math_source())
    if miss:
        raise SystemExit("engine error names the generator cannot map: " + ", ".join(miss))
    events = parse_enum(EVENT_RS.read_text(), "Event")
    book = parse_enum(BOOK_RS.read_text(), "BookEvent")
    flat = []
    for name, fields in events:
        if isinstance(fields, tuple):
            assert fields[1] == "eros_book::BookEvent", fields
            flat.extend(("book", n, f) for n, f in book)
        else:
            flat.append(("risk", name, fields))
    names = [n for _, n, _ in flat]
    assert len(names) == len(set(names)), "event name collision"

    o = []
    w = o.append
    w("//! GENERATED by solana/scripts/gen_engine_bindings.py from eros-risk `Event`/`RiskError` and")
    w("//! eros-book `BookEvent`. Do not edit; CI runs the generator with `--check`.")
    w("#![allow(clippy::all, clippy::pedantic, clippy::arithmetic_side_effects)]")
    w("")
    w("use anchor_lang::prelude::*;")
    w("use eros_risk::Event;")
    w("use eros_book::BookEvent;")
    w("")
    w("/// One engine event, with the Solidity name and field order. Wide integers are 32-byte")
    w("/// little-endian (two's complement when signed).")
    w("#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]")
    w("pub enum EngineEvent {")
    for _, n, fields in flat:
        if not fields:
            w(f"    {n},")
            continue
        w(f"    {n} {{")
        for f, t in fields:
            w(f"        {f}: {rust_ty(t)},")
        w("    },")
    w("}")
    w("")
    w("fn book(e: &BookEvent) -> EngineEvent {")
    w("    match e {")
    for src, n, fields in flat:
        if src != "book":
            continue
        pat = ", ".join(f for f, _ in fields)
        body = ", ".join(f"{f}: {conv(f, t)}" for f, t in fields)
        if fields:
            w(f"        BookEvent::{n} {{ {pat} }} => EngineEvent::{n} {{ {body} }},")
        else:
            w(f"        BookEvent::{n} => EngineEvent::{n},")
    w("    }")
    w("}")
    w("")
    w("/// The IDL mirror of one `eros_risk::Event`.")
    w("pub fn convert(e: &Event) -> EngineEvent {")
    w("    match e {")
    for src, n, fields in flat:
        if src != "risk":
            continue
        pat = ", ".join(f for f, _ in fields)
        body = ", ".join(f"{f}: {conv(f, t)}" for f, t in fields)
        if fields:
            w(f"        Event::{n} {{ {pat} }} => EngineEvent::{n} {{ {body} }},")
        else:
            w(f"        Event::{n} => EngineEvent::{n},")
    w("        Event::Book(b) => book(b),")
    w("    }")
    w("}")
    w("")

    errs = [n for n, _ in PROGRAM_ERRORS]
    for n in error_names(ERROR_RS.read_text()) + math_names():
        if n not in errs:
            errs.append(n)
    # `book_name` arms
    book_src = ERROR_RS.read_text()
    bm = book_src[book_src.index("pub fn book_name") : book_src.index("pub fn from_book")]
    for m in re.finditer(r'=>\s*"(\w+)"', bm):
        if m.group(1) not in errs:
            errs.append(m.group(1))
    msgs = dict(PROGRAM_ERRORS)
    w("/// Program errors, then every engine, book and math error name.")
    w("#[error_code]")
    w("pub enum EngineError {")
    for n in errs:
        w(f'    #[msg("{msgs.get(n, n)}")]')
        w(f"    {n},")
    w("}")
    w("")
    w("/// The program error for an engine error name.")
    w("pub fn by_name(name: &str) -> EngineError {")
    w("    match name {")
    for n in errs:
        w(f'        "{n}" => EngineError::{n},')
    w("        _ => EngineError::Unknown,")
    w("    }")
    w("}")
    w("")
    return "\n".join(o) + "\n" + generate_views()


# View result types (CP05 `view_*` instructions): Borsh mirrors returned through Anchor's return
# data, in dependency order (a nested type comes first). (source file, Rust path, name)
VIEW_STRUCTS = [
    ("crates/eros-math/src/admission.rs", "eros_math::admission::OrderSums", "OrderSums"),
    ("crates/eros-math/src/lifecycle.rs", "eros_math::lifecycle::GraceState", "GraceState"),
    ("crates/eros-math/src/pricing.rs", "eros_math::pricing::Twap", "Twap"),
    ("crates/eros-risk/src/previews.rs", "eros_risk::previews::PreviewIdentity", "PreviewIdentity"),
    ("crates/eros-risk/src/previews.rs", "eros_risk::previews::OrderPreview", "OrderPreview"),
    ("crates/eros-risk/src/previews.rs", "eros_risk::previews::AccountPreview", "AccountPreview"),
    ("crates/eros-risk/src/views.rs", "eros_risk::views::AccountRiskView", "AccountRiskView"),
    ("crates/eros-risk/src/views.rs", "eros_risk::views::MarketRiskView", "MarketRiskView"),
    ("crates/eros-risk/src/settlement.rs", "eros_risk::settlement::SettlementView", "SettlementView"),
    ("crates/eros-risk/src/sampler.rs", "eros_risk::sampler::DepthQuote", "DepthQuote"),
    ("crates/eros-risk/src/context.rs", "eros_risk::context::RiskContext", "RiskContext"),
]
# Fieldless `#[repr(u8)]` enums returned as their u8 discriminant.
VIEW_ENUMS = {
    "Stage", "PricingMode", "AccountingState", "Status", "Mode", "AdmissionMode",
    "RejectCode", "ClearingPhase", "FinalOutcome", "Admission",
}


def parse_struct(src, name):
    body = strip_comments(src)
    m = re.search(r"pub struct %s\s*\{([^}]*)\}" % re.escape(name), body)
    assert m, name
    return [(f, t.strip()) for f, t in re.findall(r"pub (\w+)\s*:\s*([^,]+),", m.group(1))]


def view_ty(t, names):
    if t in PLAIN or t == "[u8; 32]":
        return t
    if t in ("U256", "I256"):
        return "[u8; 32]"
    if t in VIEW_ENUMS:
        return "u8"
    if t in names:
        return t
    raise SystemExit(f"view field type the generator cannot map: {t}")


def view_conv(f, t, names):
    if t in PLAIN or t == "[u8; 32]":
        return f"v.{f}"
    if t in ("U256", "I256"):
        return f"v.{f}.to_le_bytes()"
    if t in VIEW_ENUMS:
        return f"v.{f} as u8"
    return f"(&v.{f}).into()"


def generate_views():
    o = []
    w = o.append
    names = set()
    w("// ---------------------------------------------------------------- view results")
    w("")
    for path, rust, name in VIEW_STRUCTS:
        fields = parse_struct((ROOT / path).read_text(), name)
        w(f"/// `{rust}`: wide integers 32-byte little-endian, enums as their u8 discriminant.")
        w("#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]")
        w(f"pub struct {name} {{")
        for f, t in fields:
            w(f"    pub {f}: {view_ty(t, names)},")
        w("}")
        w("")
        w(f"impl From<&{rust}> for {name} {{")
        w(f"    fn from(v: &{rust}) -> Self {{")
        w("        Self {")
        for f, t in fields:
            w(f"            {f}: {view_conv(f, t, names)},")
        w("        }")
        w("    }")
        w("}")
        w("")
        names.add(name)
    return "\n".join(o) + "\n"


def formatted(text):
    """The text as `cargo fmt` leaves it, so `--check` and the formatter agree."""
    import subprocess

    return subprocess.run(
        ["rustfmt", "--edition", "2021", "--emit", "stdout", "--quiet"],
        input=text,
        capture_output=True,
        text=True,
        check=True,
        cwd=ROOT,
    ).stdout


def main():
    text = formatted(generate())
    if "--check" in sys.argv:
        cur = OUT.read_text() if OUT.exists() else ""
        if cur != text:
            sys.exit(f"{OUT.relative_to(ROOT)} is stale: run solana/scripts/gen_engine_bindings.py")
        print("engine bindings up to date")
        return
    OUT.write_text(text)
    print(f"wrote {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
