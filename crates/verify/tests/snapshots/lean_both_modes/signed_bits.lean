import Verify.Spec.Contract

/-!
Specs of `tests/snapshots/lean_both_modes/signed_bits.sol`, exported by solar-verify 0.3.0 with `--emit-lean-spec`.
Generated: do not edit.
-/

namespace SolidCore.Spec.Export.signed_bits

open SolidCore.Spec

/-- What the specs were exported from and are about. -/
def manifest : Manifest :=
  { source := "tests/snapshots/lean_both_modes/signed_bits.sol",
    sourceSha256 := "d9853d12cfbba37d0cebb6e637e0a0cba4f93591bdcf9800678324e5bceba395",
    compiler := "",
    options := [],
    bytecodeSha256 := "" }

/-- The specs of `C`. -/
def C : Bundle where
  fuel := 1
  spec :=
  { name := "C",
    fns := [
    { name := "low",
      params := [("a", (.int 8))],
      ret := (.int 8),
      body := .ite (.bin .ge (.bin .band (.var "a") (.un .neg (.lit 128))) (.lit 57896044618658097711785492504343953926634992332820282019728792003956564819968)) (.bin .sub (.bin .band (.var "a") (.un .neg (.lit 128))) (.lit 115792089237316195423570985008687907853269984665640564039457584007913129639936)) (.bin .band (.var "a") (.un .neg (.lit 128))),
      isOpaque := false },
    { name := "steps",
      params := [("a", (.int 8))],
      ret := (.int 8),
      body := .ite (.bin .ge (.bin .mod (.bin .bxor (.ite (.bin .ge (.bin .bor (.var "a") (.lit 1)) (.lit 57896044618658097711785492504343953926634992332820282019728792003956564819968)) (.bin .sub (.bin .bor (.var "a") (.lit 1)) (.lit 115792089237316195423570985008687907853269984665640564039457584007913129639936)) (.bin .bor (.var "a") (.lit 1))) (.var "a")) (.lit 256)) (.lit 128)) (.bin .sub (.bin .mod (.bin .bxor (.ite (.bin .ge (.bin .bor (.var "a") (.lit 1)) (.lit 57896044618658097711785492504343953926634992332820282019728792003956564819968)) (.bin .sub (.bin .bor (.var "a") (.lit 1)) (.lit 115792089237316195423570985008687907853269984665640564039457584007913129639936)) (.bin .bor (.var "a") (.lit 1))) (.var "a")) (.lit 256)) (.lit 256)) (.bin .mod (.bin .bxor (.ite (.bin .ge (.bin .bor (.var "a") (.lit 1)) (.lit 57896044618658097711785492504343953926634992332820282019728792003956564819968)) (.bin .sub (.bin .bor (.var "a") (.lit 1)) (.lit 115792089237316195423570985008687907853269984665640564039457584007913129639936)) (.bin .bor (.var "a") (.lit 1))) (.var "a")) (.lit 256)),
      isOpaque := false }],
    invariants := [
    ],
    ghosts := [],
    specs := [
    { name := "C.both_signed",
      selector := 0x7aced60e,
      params := [(.int 8), (.int 8)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .implies (.bin .and (.bin .lt (.arg 0) (.lit 0)) (.bin .lt (.arg 1) (.lit 0))) (.bin .lt (.ite (.bin .ge (.bin .mod (.bin .band (.arg 0) (.arg 1)) (.lit 256)) (.lit 128)) (.bin .sub (.bin .mod (.bin .band (.arg 0) (.arg 1)) (.lit 256)) (.lit 256)) (.bin .mod (.bin .band (.arg 0) (.arg 1)) (.lit 256))) (.lit 0)))],
      succeedsIf := [] },
    { name := "C.mixed_width",
      selector := 0x9fcd5e65,
      params := [(.int 8), (.uint 16)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ite (.bin .ge (.bin .mod (.bin .bor (.arg 0) (.arg 1)) (.lit 131072)) (.lit 65536)) (.bin .sub (.bin .mod (.bin .bor (.arg 0) (.arg 1)) (.lit 131072)) (.lit 131072)) (.bin .mod (.bin .bor (.arg 0) (.arg 1)) (.lit 131072))) (.ite (.bin .ge (.bin .mod (.bin .bor (.arg 0) (.arg 1)) (.lit 131072)) (.lit 65536)) (.bin .sub (.bin .mod (.bin .bor (.arg 0) (.arg 1)) (.lit 131072)) (.lit 131072)) (.bin .mod (.bin .bor (.arg 0) (.arg 1)) (.lit 131072))))],
      succeedsIf := [] },
    { name := "C.refuted_negative_literal",
      selector := 0xabb366f3,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ite (.bin .ge (.bin .band (.arg 0) (.un .neg (.lit 1))) (.lit 57896044618658097711785492504343953926634992332820282019728792003956564819968)) (.bin .sub (.bin .band (.arg 0) (.un .neg (.lit 1))) (.lit 115792089237316195423570985008687907853269984665640564039457584007913129639936)) (.bin .band (.arg 0) (.un .neg (.lit 1)))) (.arg 0))],
      succeedsIf := [] },
    { name := "C.computed_negated",
      selector := 0xccdd5668,
      params := [(.uint 256), (.uint 256), (.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ite (.bin .ge (.bin .bxor (.bin .sub (.arg 0) (.arg 1)) (.arg 2)) (.lit 57896044618658097711785492504343953926634992332820282019728792003956564819968)) (.bin .sub (.bin .bxor (.bin .sub (.arg 0) (.arg 1)) (.arg 2)) (.lit 115792089237316195423570985008687907853269984665640564039457584007913129639936)) (.bin .bxor (.bin .sub (.arg 0) (.arg 1)) (.arg 2))) (.ite (.bin .ge (.bin .bxor (.bin .sub (.arg 0) (.arg 1)) (.arg 2)) (.lit 57896044618658097711785492504343953926634992332820282019728792003956564819968)) (.bin .sub (.bin .bxor (.bin .sub (.arg 0) (.arg 1)) (.arg 2)) (.lit 115792089237316195423570985008687907853269984665640564039457584007913129639936)) (.bin .bxor (.bin .sub (.arg 0) (.arg 1)) (.arg 2))))],
      succeedsIf := [] },
    { name := "C.unsigned_only",
      selector := 0xe57ea022,
      params := [(.uint 256)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .le (.bin .band (.arg 0) (.lit 255)) (.lit 255))],
      succeedsIf := [] },
    { name := "C.state_signed",
      selector := 0x6bf63a73,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .eq (.ite (.bin .ge (.bin .mod (.bin .bxor (.load (.slot 0) (.lit 0) 1 (.int 8)) (.old (.load (.slot 0) (.lit 0) 1 (.int 8)))) (.lit 256)) (.lit 128)) (.bin .sub (.bin .mod (.bin .bxor (.load (.slot 0) (.lit 0) 1 (.int 8)) (.old (.load (.slot 0) (.lit 0) 1 (.int 8)))) (.lit 256)) (.lit 256)) (.bin .mod (.bin .bxor (.load (.slot 0) (.lit 0) 1 (.int 8)) (.old (.load (.slot 0) (.lit 0) 1 (.int 8)))) (.lit 256))) (.ite (.bin .ge (.bin .mod (.bin .bxor (.load (.slot 0) (.lit 0) 1 (.int 8)) (.old (.load (.slot 0) (.lit 0) 1 (.int 8)))) (.lit 256)) (.lit 128)) (.bin .sub (.bin .mod (.bin .bxor (.load (.slot 0) (.lit 0) 1 (.int 8)) (.old (.load (.slot 0) (.lit 0) 1 (.int 8)))) (.lit 256)) (.lit 256)) (.bin .mod (.bin .bxor (.load (.slot 0) (.lit 0) 1 (.int 8)) (.old (.load (.slot 0) (.lit 0) 1 (.int 8)))) (.lit 256))))],
      succeedsIf := [] },
    { name := "C.binder_signed",
      selector := 0xcd81bf71,
      params := [],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.all "k" (.int 16) (.bin .eq (.ite (.bin .ge (.bin .band (.var "k") (.lit 0)) (.lit 57896044618658097711785492504343953926634992332820282019728792003956564819968)) (.bin .sub (.bin .band (.var "k") (.lit 0)) (.lit 115792089237316195423570985008687907853269984665640564039457584007913129639936)) (.bin .band (.var "k") (.lit 0))) (.lit 0)))],
      succeedsIf := [] },
    { name := "C.helpers",
      selector := 0x130fba5e,
      params := [(.int 8)],
      rets := [],
      payable := false,
      requires := [],
      ensures := [
        (.bin .and (.bin .eq (.call "low" [(.arg 0)]) (.call "low" [(.arg 0)])) (.bin .eq (.call "steps" [(.arg 0)]) (.call "steps" [(.arg 0)])))],
      succeedsIf := [] }] }

/-- Every spec function call resolves and nests within the fuel. -/
theorem C_wf : C.WF = true := by decide +kernel

/-- Trusted-base items these specs' proofs rely on beyond the verdict
(`SolidCore.Spec.Assumptions`). -/
def trusted : List String := []

end SolidCore.Spec.Export.signed_bits
