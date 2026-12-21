#!/usr/bin/env python3
"""Write the gas certificate module of a contract's exported stages: the checker with contexts
and gas (untrusted inference, kernel-checked).

gen_ctxgas.py GEN_DIR --module-prefix NAME.gen.C --contract C --final evmN --skip B,B --out OUT.lean

--skip names the blocks of the final EVM IR outside the loop checker's fragment that no call in
the statement reaches (a permit path's STATICCALL, GAS and return data, say): the module states
guarded, the final EVM IR with each of them a jump to itself, and proves by the kernel's
evaluation that AssembleCtxGas.checkXL accepts the exact bytecode against the final EVM IR,
every other block checked in each of its calling contexts with memory below the inferred top.
That the statement's calls never reach a skipped block is a stage (guard_run), proved apart by
symbolic execution.

What it reads is parsed once into the dataclasses below, closed and typed with gas_path's strict
readers (a refusal names the key): the export's manifest.json (Manifest, as solar's
codegen/src/lean_stages.rs writes it) and asm_ctxl.infer_ctx's result (CtxInference, the fields
asm_ctxl hands out). What it returns is a CtxGasInfo.
"""

import argparse
import collections.abc
import dataclasses
import json
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import asm_cert
import asm_ctxl
import export_ns
import gas_path
from gas_path import (
    SchemaError,
    read_bool,
    read_list,
    read_optional,
    read_record,
    read_str,
    read_u32,
    read_u64,
)


class CtxGasError(Exception):
    """The inference cannot certify this program (its message is the CLI's error line)."""


def read_hex(v, where):
    """Bytes written as hex digits (no 0x), two per byte."""
    s = read_str(v, where)
    if not re.fullmatch(r"(?:[0-9a-fA-F]{2})*", s):
        raise SchemaError(f"error: {where}: not hex bytes")
    return bytes.fromhex(s)


def read_sha256(v, where):
    """A SHA-256 digest: 64 lowercase hex digits."""
    s = read_str(v, where)
    if not re.fullmatch(r"[0-9a-f]{64}", s):
        raise SchemaError(
            f"error: {where}: not a SHA-256 digest (64 lowercase hex digits)"
        )
    return s


def read_stage_kind(v, where):
    """The kinds solar's lean_stages.rs ranks a manifest's stages by."""
    s = read_str(v, where)
    if s not in ("mir", "sched", "evm", "bytecode"):
        raise SchemaError(f"error: {where}: unknown stage kind {s!r}")
    return s


def read_seq(item):
    """A Python list or tuple of asm_ctxl's (it hands out both), item by item, as a tuple."""

    def read(v, where):
        if not isinstance(v, (list, tuple)):
            raise SchemaError(
                f"error: {where}: expected a list, got {type(v).__name__}"
            )
        return tuple(item(x, f"{where}[{i}]") for i, x in enumerate(v))

    return read


read_nat = gas_path.read_int(0)


def read_pair(v, where):
    t = read_seq(read_nat)(v, where)
    if len(t) != 2:
        raise SchemaError(f"error: {where}: expected a pair, got {len(t)} items")
    return t


@dataclasses.dataclass(frozen=True)
class SourceFile:
    path: str
    sha256: str

    @classmethod
    def parse(cls, v, where):
        return cls(**read_record(v, where, {"path": read_str, "sha256": read_sha256}))


@dataclasses.dataclass(frozen=True)
class ManifestStage:
    """One stage the manifest lists: its Lean file, definition, kind, index, pass and digest."""

    file: str
    definition: str
    kind: str
    index: int
    pass_: str
    sha256: str

    @classmethod
    def parse(cls, v, where):
        return cls(
            **read_record(
                v,
                where,
                {
                    "file": read_str,
                    "definition": read_str,
                    "kind": read_stage_kind,
                    "index": read_u32,
                    "pass": read_str,
                    "sha256": read_sha256,
                },
                rename={"pass": "pass_"},
            )
        )


@dataclasses.dataclass(frozen=True)
class DataEntry:
    key: str
    offset: int
    size: int

    @classmethod
    def parse(cls, v, where):
        return cls(
            **read_record(
                v, where, {"key": read_str, "offset": read_u64, "size": read_u64}
            )
        )


@dataclasses.dataclass(frozen=True)
class ImmutableEntry:
    id: int
    start: int
    bytes: int

    @classmethod
    def parse(cls, v, where):
        return cls(
            **read_record(
                v, where, {"id": read_u32, "start": read_u64, "bytes": read_u32}
            )
        )


@dataclasses.dataclass(frozen=True)
class Manifest:
    """An export's manifest.json. namespace is None in exports from before solar wrote it; data
    and immutables are None when the runtime has none (solar leaves the keys out)."""

    contract: str
    sources: tuple[SourceFile, ...]
    compiler: str
    arguments: tuple[str, ...]
    evm_version: str
    optimization: str
    options: str
    stages: tuple[ManifestStage, ...]
    bytecode: bytes
    bytecode_sha256: str
    namespace: str | None
    data: tuple[DataEntry, ...] | None
    immutables: tuple[ImmutableEntry, ...] | None

    @classmethod
    def parse(cls, v, where="manifest.json"):
        return cls(
            **read_record(
                v,
                where,
                {
                    "contract": read_str,
                    "sources": read_list(SourceFile.parse),
                    "compiler": read_str,
                    "arguments": read_list(read_str),
                    "evm_version": read_str,
                    "optimization": read_str,
                    "options": read_str,
                    "stages": read_list(ManifestStage.parse),
                    "bytecode": read_hex,
                    "bytecode_sha256": read_sha256,
                },
                optional={
                    "namespace": read_str,
                    "data": read_list(DataEntry.parse),
                    "immutables": read_list(ImmutableEntry.parse),
                },
            )
        )

    @classmethod
    def load(cls, gen):
        return cls.parse(json.loads((pathlib.Path(gen) / "manifest.json").read_text()))


@dataclasses.dataclass(frozen=True)
class Ctx:
    """One calling context of a block, as asm_ctxl infers it: the stack it needs and its most,
    each entry word's type (None when unknown), each entry word's labels, its successors (target
    block, context) and the return labels it may hold."""

    need: int
    max: int
    types: tuple[bool | None, ...]
    labs: tuple[tuple[int, ...] | None, ...]
    succ: tuple[tuple[int, int], ...]
    rets: tuple[int, ...]

    @classmethod
    def parse(cls, v, where):
        return cls(
            **read_record(
                v,
                where,
                {
                    "need": read_nat,
                    "max": read_nat,
                    "types": read_seq(read_optional(read_bool)),
                    "labs": read_seq(read_optional(read_seq(read_nat))),
                    "succ": read_seq(read_pair),
                    "rets": read_seq(read_nat),
                },
            )
        )

    def for_asm_ctxl(self):
        """This context in asm_ctxl's own shape, for lean_ctx_cert."""
        return {
            "need": self.need,
            "max": self.max,
            "types": list(self.types),
            "labs": list(self.labs),
            "succ": list(self.succ),
            "rets": list(self.rets),
        }


@dataclasses.dataclass(frozen=True)
class CtxInference:
    """asm_ctxl.infer_ctx's result: each labelled block's offset, the turned blocks, each block's
    items, the return labels, the base certificate's flags and each block's contexts."""

    offsets: tuple[int, ...]
    turned: tuple[int, ...]
    costs: tuple[int, ...]
    rets: tuple[int, ...]
    env: bool
    reads: bool
    calls: bool
    ctxs: tuple[tuple[Ctx, ...], ...]

    @classmethod
    def parse(cls, v, where="asm_ctxl.infer_ctx"):
        return cls(
            **read_record(
                v,
                where,
                {
                    "offsets": read_seq(read_nat),
                    "turned": read_seq(read_nat),
                    "costs": read_seq(read_nat),
                    "rets": read_seq(read_nat),
                    "env": read_bool,
                    "reads": read_bool,
                    "calls": read_bool,
                    "ctxs": read_seq(read_seq(Ctx.parse)),
                },
            )
        )

    def for_asm_ctxl(self):
        """This inference in asm_ctxl's own shape (lists, as infer_ctx built them), for
        lean_ctx_cert, which takes a dict."""
        return {
            "offsets": list(self.offsets),
            "turned": list(self.turned),
            "costs": list(self.costs),
            "rets": list(self.rets),
            "env": self.env,
            "reads": self.reads,
            "calls": self.calls,
            "ctxs": [[x.for_asm_ctxl() for x in row] for row in self.ctxs],
        }


@dataclasses.dataclass(frozen=True)
class CtxGasInfo(collections.abc.Mapping):
    """What generate found: the memory top, whether the checked blocks read the caller or hash
    (env) or other environment words (reads), each block's items (0 for a block of F), the
    unchecked blocks F and notes for the CLI.

    Read it by attribute. It is also a read-only Mapping of its fields, transitionally, for the
    callers outside this sweep that still treat it as a dict: generic.py's ctx_route and
    shape_gen.py index it by the keys reads and F, and test_any_caller_emit.py copies it with
    dict(info, reads=True)."""

    top: int
    env: bool
    reads: bool
    costs: list
    F: list
    notes: list

    def __getitem__(self, key):
        if key not in self._names():
            raise KeyError(key)
        return getattr(self, key)

    def __iter__(self):
        return iter(self._names())

    def __len__(self):
        return len(self._names())

    def _names(self):
        return tuple(f.name for f in dataclasses.fields(self))


def gas_bound(info, fuel):
    """AssembleLoop.gasBoundL of the certificate's base for FUEL blocks: 22100 per item times the
    final EVM IR's block fuel times the largest checked block's items, plus memory to the top.
    Untrusted: the proof that uses it states it and the kernel checks it (gas_le)."""
    bmax = max(info.costs) if info.costs else 0
    words = info.top // 32
    return 22100 * (fuel * bmax) + 3 * words + words * words // 512


def exact_bound(gen, final):
    """The exact gas of the final EVM IR's straight-line paths (gas_path.py): (the largest
    required gas of any path, the paths), each path with its debits, required and charged gas.
    A statement whose every path is straight-line can state the largest required gas in place of
    gas_bound's, with the exact charge as a further conjunct, once a module proves each path
    (Verify.Gas.Path in solidity-lean; the kernel checks the numbers there). Raises CtxGasError
    when gas_path refuses the program (a loop, a slot or memory offset no push fixes, a slot
    written twice, a gas-dependent opcode)."""
    try:
        ps = gas_path.paths(gas_path.load(gen, final))
    except gas_path.PathError as e:
        raise CtxGasError(str(e)) from None
    return max(p.required for p in ps), ps


def generate(
    gen, module_prefix, contract, final, skip=None, slice_from=None, selector=None
):
    """The module text and what the inference found: (text, CtxGasInfo).
    Raises CtxGasError when the program is outside what the checker can certify, including when
    asm_ctxl's or asm_cert's inference stops (they exit with the CLI's error line, such as a block
    entered in two contexts)."""
    try:
        return _generate(
            gen, module_prefix, contract, final, skip, slice_from, selector
        )
    except SystemExit as e:
        why = (
            e.code
            if isinstance(e.code, str)
            else f"error: the inference exits ({e.code})"
        )
        raise CtxGasError(why) from None
    except SchemaError as e:
        raise CtxGasError(str(e)) from None


def _generate(gen, module_prefix, contract, final, skip, slice_from, selector):
    a = argparse.Namespace(
        gen=pathlib.Path(gen),
        module_prefix=module_prefix,
        contract=contract,
        final=final,
        skip=skip,
        slice_from=slice_from,
        selector=selector,
    )
    notes = []
    final_mod = a.final[0].upper() + a.final[1:]
    text = (a.gen / f"{final_mod}.lean").read_text()
    code = Manifest.load(a.gen).bytecode
    blocks = asm_cert.parse_program(text)
    n = len(blocks)

    def succ(b):
        out, term = set(), False
        for i in blocks[b]:
            if i[0] == "jump":
                out.add(i[1])
                term = True
                break
            if i[0] == "jumpi":
                out.add(i[1])
            if i[0] == "pushLabel":
                out.add(i[1])
            if i[0] in ("ret", "revert", "stop", "jumpDyn", "jumpTable", "invalid"):
                term = True
                break
        if not term:
            out.add(b + 1)
        return out

    if a.selector is not None:
        sel = int(a.selector, 16)
        hits = set()
        for bl in blocks:
            for x, y, z in zip(bl, bl[1:], bl[2:]):
                if x == ("push", sel) and y == ("stack", "eq") and z[0] == "jumpi":
                    hits.add(z[1])
        if len(hits) != 1:
            raise CtxGasError(
                f"error: the dispatcher jumps on selector {a.selector} to {sorted(hits)}, not one block"
            )
        a.slice_from = hits.pop()
        notes.append(f"selector {a.selector}: block {a.slice_from}")
    if a.slice_from is not None:
        # Untrusted: a block left out of F is checked, and the guard stage proves that no call of
        # the statement enters a block of F, so a wrong slice only makes a proof fail.
        seen, work = {0, 1}, [a.slice_from]
        while work:
            b = work.pop()
            if b in seen or b >= n:
                continue
            seen.add(b)
            work.extend(succ(b))
        F = [b for b in range(n) if b not in seen]
    else:
        F = sorted(int(x) for x in (a.skip or "").split(",") if x)
    if 0 in F or any(b >= n for b in F):
        raise CtxGasError(
            "error: --skip names the entry block or a block past the program"
        )
    turned, _offsets, _labelled = asm_cert.layout(blocks, code)
    inf = CtxInference.parse(asm_ctxl.infer_ctx(text, code, skip=F))
    # A block of F is never entered (the guard stage), so it needs no items: the bound's largest block
    # is the largest one a call of the statement runs.
    costs = [0 if b in F else x for b, x in enumerate(inf.costs)]
    # Memory reached by the checked blocks, in every context: constant offsets only.
    top, bail = 0, []
    for b in range(n):
        if b in F:
            continue
        for x in inf.ctxs[b]:
            ty = [bool(v) if v is not None else False for v in x.types]
            _, _, t = asm_cert.run_block(
                blocks, turned, list(inf.rets), b, x.need, ty, False, bail
            )
            top = max(top, t)
    if bail:
        raise CtxGasError(
            f"error: blocks {sorted(set(bail))} reach memory at offsets the checker does not know"
        )
    top = (top + 31) // 32 * 32
    env = any(
        i[0] == "effect" and i[1] in ("caller", "keccak256")
        for b in range(n)
        if b not in F
        for i in blocks[b]
    )
    reads = any(i[0] == "env" for b in range(n) if b not in F for i in blocks[b])
    cert = asm_ctxl.lean_ctx_cert(
        dataclasses.replace(inf, costs=tuple(costs)).for_asm_ctxl()
    )
    # One field per line: the base certificate's flags on one line do not parse after a list.
    cert = cert.replace("top := 2 ^ 140", f"top := {top}")
    cert = re.sub(
        r"env := (true|false), reads := (true|false), calls := (true|false)",
        f"env := {'true' if env else 'false'}, reads := {'true' if reads else 'false'}",
        cert,
    )
    # Each flag of the base certificate on its own line, as Lean parses them.
    cert = cert.replace(", env := ", ",\n      env := ").replace(
        ", reads := ", ",\n      reads := "
    )
    # The guarded program: the same text with each skipped block a jump to itself.
    m = re.search(r"\{ blocks := \[\n", text)
    start = m.end()  # ty: ignore[unresolved-attribute]
    end = text.rindex("] }")
    body = text[start:end]
    parts = re.split(r"(?m)^(    -- bb\d+\n)", body)
    heads, bodies = parts[1::2], parts[2::2]
    if len(bodies) != n:
        raise CtxGasError(f"error: {len(bodies)} blocks in the text, {n} parsed")
    out_blocks = []
    for b, (h, bl) in enumerate(zip(heads, bodies)):
        if b in F:
            sep = "," if b < n - 1 else ""
            bl = f"    [.jump {b}]{sep}\n"
        out_blocks.append(h + bl)
    guarded = "{ blocks := [\n" + "".join(out_blocks) + "] }"
    export = export_ns.of_gen(a.gen)
    ns = f"{export}.CtxGas"
    q = "\x60"
    out = f"""import {a.module_prefix}.{final_mod}
import {a.module_prefix}.Bytecode
import SolidCore.Refinement.Solar.AssembleCtxGas
import SolidCore.Refinement.Solar.AssembleCheckFast
import SolidCore.Refinement.Solar.AssembleCtxCall

-- Generated by solar's tools/certify/gen_ctxgas.py from the run's export; do not edit.

/-!
# {a.contract}: the exact bytecode against the final EVM IR, with contexts and a gas bound

{q}cx{q} is tools/certify/asm_ctxl.py's inferred certificate (untrusted data) with the memory bound
{top} of every block but {F}: those are outside the loop checker's fragment and {q}checkXL{q} leaves
them unchecked. {q}check_ok{q}: the kernel evaluates {q}AssembleCtxGas.checkXL{q} of {q}{a.final}{q} against the
exact bytecode, with RETURNDATASIZE in its effect form ({q}AssembleCtx.norm{q}, the same runs:
{q}AssembleCtx.run_norm{q}). {q}guarded{q} is that program with those blocks a jump to themselves
({q}guarded_eq{q}); that the statement's calls never reach them is the stage {q}guard_run{q}.
-/

namespace {ns}

open SolidCore.Refinement.Solar SolidCore.Refinement.Solar.AssembleCtx

/-- The exact runtime bytecode, byte by byte. -/
abbrev bytes : List Nat := {export}.bytecode

def code : ByteArray := ⟨(bytes.map UInt8.ofNat).toArray⟩

/-- The final EVM IR. -/
abbrev prog : SolidCore.Refinement.Solar.Assemble.Program := {export}.{a.final}

/-- The blocks outside the checker's fragment. -/
def F : List Nat := {F}

def cx : CtxCert :=
  {cert}

set_option maxRecDepth 100000 in
/-- The checker with contexts and gas accepts the exact bytes against the final EVM IR: one kernel
evaluation of its fast form (the walk on the code's suffixes, which implies the labels' check). -/
theorem check_ok : AssembleCtxGas.checkXL F (AssembleCtx.norm prog) code cx = true :=
  AssembleCtxGas.checkXL_of_checkXLS (by decide +kernel)

/-- The final EVM IR with each block of {q}F{q} a jump to itself. -/
def guarded : SolarTV.EVM.Program.Program :=
  {guarded}

theorem guarded_eq : AssembleCtxGas.guard F (AssembleCtx.norm prog) = guarded := rfl

/-- info: '{ns}.check_ok' depends on axioms: [propext, Quot.sound] -/
#guard_msgs (whitespace := lax) in
#print axioms check_ok

end {ns}
"""
    return out, CtxGasInfo(top=top, env=env, reads=reads, costs=costs, F=F, notes=notes)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("gen", type=pathlib.Path)
    ap.add_argument("--module-prefix", required=True)
    ap.add_argument("--contract", required=True)
    ap.add_argument("--final", required=True)
    ap.add_argument("--skip", default=None)
    ap.add_argument(
        "--slice-from",
        default=None,
        type=int,
        help="skip every block but the entry's dispatcher (blocks 0 and 1) and those reachable "
        "from this block (a function's entry): its jumps, falls and the labels it pushes",
    )
    ap.add_argument(
        "--selector",
        default=None,
        help="--slice-from the block the dispatcher jumps to on this selector (push SEL; eq; jumpi B)",
    )
    ap.add_argument("--out", required=True, type=pathlib.Path)
    a = ap.parse_args()
    try:
        out, info = generate(
            a.gen,
            a.module_prefix,
            a.contract,
            a.final,
            a.skip,
            a.slice_from,
            a.selector,
        )
    except CtxGasError as e:
        raise SystemExit(str(e)) from None
    for n in info.notes:
        print(n)
    a.out.write_text(out)
    print(f"top={info.top} env={info.env} reads={info.reads}")


if __name__ == "__main__":
    main()
