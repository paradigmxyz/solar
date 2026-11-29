#include specs/Math.spec
#include specs/CollateralBitmap.spec
#targets harness/CollateralBitmapHarness.sol
# CollateralBitmap.spec's two strong invariants alone (with the mulDiv contracts), so they can be
# timed without the other areas' asserts on the same functions.

# UtilsLib.clearBit opaque with its exact contract (as in alt/Reverts.spec), so the cleared bitmap
# Midnight stores is the same term as the spec's UtilsLib.clearBit(prev, i) that LiqSpec.clearBitKeeps
# names. CollateralBitmapLemmas.clearBitCountLe is proved in the shared tree (targets.txt), where
# clearBit is not opaque; its statement means the same here, by the contract below.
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
# countBits summarized by its own (uninterpreted) application, so supplyCollateral's queries do not
# carry its SWAR multiply; the count invariant needs nothing else about it (PopLemmas, through
# CollateralBitmapLemmas.clearBitCountLe, relates counts).
# Verified here: --only UtilsLib.countBits src/libraries/UtilsLib.sol. succeeds-if true carries the
# zero case into specs (the constructor's check).
== function UtilsLib.countBits
@custom:succeeds-if true
@custom:ensures x == 0 ==> result == 0
