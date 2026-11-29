#include specs/Math.spec
#include specs/NoDebtWithoutCollateral.spec
#targets harness/Liq.sol
# NoDebtWithoutCollateral's strong invariant alone (MidnightNoDebt, run with --only MidnightNoDebt):
# the mulDiv contracts, without the other areas' asserts on the same functions; liquidate runs in
# alt/liq-nodebt-liq.spec. The position is (ndId, ndUser), ghosts nothing writes. Below:
# countBits' zero-case contract (as alt/liq-bits.inc; clearBit stays concrete here, which the
# liquidate loop invariant needs), isHealthy's empty-bitmap case, and per-function steps; each
# assert is proved, then assumed.
@define ND_INV (liquidationLocked(ndId, ndUser) || (position[ndId][ndUser].collateralBitmap == 0 ==> position[ndId][ndUser].debt == 0))
@define ND_SELLER (ndId == id && ndUser == seller)

== contract Midnight
@custom:spec-import ../harness/LiqSpec.sol
@custom:ghost bool ndLk
@custom:ghost uint128 ndDebt2
@custom:ghost uint128 ndBm2

# setBit opaque with its exact contract (as alt/liq-bits.inc), so LiqSpec.setBitKeepsIf names the
# stored bitmap (clearBit stays concrete: the liquidate loop invariant computes clearBit(2^k, k)).
== function UtilsLib.setBit
@custom:opaque
@custom:ensures result == setBit(bitmap, bit)
== statement UtilsLib.setBit /return uint128\(bitmap \| \(1 << bit\)\);/
@custom:reveal setBit(bitmap, bit)

== function UtilsLib.countBits
@custom:succeeds-if true
@custom:ensures x == 0 ==> result == 0

# isHealthy: an empty bitmap gives maxDebt 0, so a position with debt and no collateral is unhealthy.
== statement Midnight.isHealthy /while \(_collateralBitmap != 0\)/
@custom:invariant _position.collateralBitmap == 0 ==> (_collateralBitmap == 0 && maxDebt == 0)

# multicall: the invariant at each delegatecall (each reenters an entry point that keeps it).
== statement Midnight.multicall /for \(uint256 i = 0; i < calls\.length; i\+\+\)/
@custom:invariant ND_INV

# take: before the first callback only the buyer's and seller's debts changed (the buyer's down) and
# only the seller's lock (set).
== statement Midnight.take /if \(buyerCallback != address\(0\)\) \{/
@custom:assert ND_SELLER ==> liquidationLocked(ndId, ndUser)
@custom:assert !ND_SELLER ==> liquidationLocked(ndId, ndUser) == old(liquidationLocked(ndId, ndUser))
@custom:assert !ND_SELLER ==> position[ndId][ndUser].debt <= old(position[ndId][ndUser].debt) && position[ndId][ndUser].collateralBitmap == old(position[ndId][ndUser].collateralBitmap)
@custom:assert ND_INV

# take's exit: restoring the seller's lock changes no other lock, and a seller left unlocked is
# healthy, so has collateral or no debt.
== statement Midnight.take /if \(sellerCallback != address\(0\)\) \{/
@custom:assert ND_INV
== statement Midnight.take /^        \}$/#3
@custom:assert ND_INV
== statement Midnight.take /if \(!wasLocked\) UtilsLib\.tExchange/
@custom:ghost ndLk = liquidationLocked(ndId, ndUser)
@custom:ghost ndDebt2 = position[ndId][ndUser].debt
@custom:ghost ndBm2 = position[ndId][ndUser].collateralBitmap

== statement Midnight.take /require\(liquidationLocked\(id, seller\) \|\| isHealthy/
@custom:assert !ND_SELLER ==> liquidationLocked(ndId, ndUser) == ndLk
@custom:assert position[ndId][ndUser].debt == ndDebt2 && position[ndId][ndUser].collateralBitmap == ndBm2
@custom:assert !ND_SELLER ==> ND_INV

== statement Midnight.take /return \(buyerAssets, sellerAssets\);/
@custom:assert ND_SELLER ==> (liquidationLocked(id, seller) || position[id][seller].collateralBitmap != 0 || position[id][seller].debt == 0)
@custom:assert !ND_SELLER ==> liquidationLocked(ndId, ndUser) == ndLk
@custom:assert position[ndId][ndUser].debt == ndDebt2 && position[ndId][ndUser].collateralBitmap == ndBm2
@custom:assert ND_INV

# supplyCollateral: setting a bit leaves the bitmap nonzero; otherwise the bitmap and debt are as found.
== statement Midnight.supplyCollateral /_position\.collateralBitmap = newCollateralBitmap;/
@custom:use LiqSpec.setBitKeepsIf(_position.collateralBitmap, newCollateralBitmap, collateralIndex, collateralIndex)
@custom:broadcast-use LiqSpec.bitOfZeroAll
@custom:assert newCollateralBitmap != 0

== statement Midnight.supplyCollateral /emit EventsLib\.SupplyCollateral/
@custom:assert position[ndId][ndUser].debt == old(position[ndId][ndUser].debt) && liquidationLocked(ndId, ndUser) == old(liquidationLocked(ndId, ndUser))
@custom:assert position[ndId][ndUser].collateralBitmap == old(position[ndId][ndUser].collateralBitmap) || position[ndId][ndUser].collateralBitmap != 0
@custom:assert ND_INV

# liquidate: proved in alt/liq-nodebt-liq.spec (run with --only MidnightNoDebt.liquidate), from
# liquidateRealizesBadDebt's bound debt <= S(true) and S(true) == 0 for an empty bitmap.
