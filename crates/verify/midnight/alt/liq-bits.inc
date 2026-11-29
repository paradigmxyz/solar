# Bit-function summaries for the liq alt trees that reason about bitmap writes (included by
# alt/liq-bitmap.spec and alt/liq-nodebt.spec): setBit and clearBit opaque with their exact
# contracts (as alt/Reverts.spec does), so a stored bitmap and the spec's UtilsLib.clearBit(prev, i)
# are one term; countBits with only its zero case, so supplyCollateral's queries do not carry its
# SWAR multiply (callers keep pure-call linking; verified here with
# --only UtilsLib.countBits src/libraries/UtilsLib.sol, 3 s). See GAPS.md.
== function UtilsLib.clearBit
@custom:opaque
@custom:ensures result == clearBit(bitmap, bit)
== statement UtilsLib.clearBit /return uint128\(bitmap & ~\(1 << bit\)\);/
@custom:reveal clearBit(bitmap, bit)
== function UtilsLib.setBit
@custom:opaque
@custom:ensures result == setBit(bitmap, bit)
== statement UtilsLib.setBit /return uint128\(bitmap \| \(1 << bit\)\);/
@custom:reveal setBit(bitmap, bit)
== function UtilsLib.countBits
@custom:succeeds-if true
@custom:ensures x == 0 ==> result == 0
