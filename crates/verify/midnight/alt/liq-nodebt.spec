#include specs/Math.spec
#include specs/LiquidationProfitability.spec
#include specs/NoDebtWithoutCollateral.spec
#targets harness/Liq.sol
# NoDebtWithoutCollateral's strong invariant alone (MidnightNoDebt, run with --only MidnightNoDebt):
# the mulDiv contracts and the liquidate loop invariant it rests on, without the other areas'
# asserts on the same functions. The position is (ndId, ndUser), ghosts nothing writes. Below:
# countBits' zero-case contract (as alt/liq-bits.inc; clearBit stays concrete here, which the
# liquidate loop invariant needs), isHealthy's empty-bitmap case, and per-function steps; each
# assert is proved, then assumed.
@define ND_INV (liquidationLocked(ndId, ndUser) || (position[ndId][ndUser].collateralBitmap == 0 ==> position[ndId][ndUser].debt == 0))
@define ND_SELLER (ndId == id && ndUser == seller)

== contract Midnight
@custom:spec-import ../harness/LiqSpec.sol
@custom:ghost bool ndLk
@custom:ghost uint128 ndB0
@custom:ghost uint128 ndC0
@custom:ghost uint128 ndDebt2
@custom:ghost uint128 ndBm2
@custom:ghost bool ndInv2

# setBit and clearBit opaque with their exact contracts (as alt/liq-bits.inc), so LiqSpec's If-lemmas
# name the stored bitmap; liquidate's loop reveals its clearBit (the NoDebtWithoutCollateral loop
# invariant computes clearBit(2^k, k)).
== function UtilsLib.clearBit
@custom:opaque
@custom:ensures result == clearBit(bitmap, bit)
== statement UtilsLib.clearBit /return uint128\(bitmap & ~\(1 << bit\)\);/
@custom:reveal clearBit(bitmap, bit)
== statement Midnight.liquidate /_collateralBitmap = _collateralBitmap\.clearBit\(i\);/
@custom:reveal UtilsLib.clearBit(_collateralBitmap, i)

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
== statement Midnight.take /if \(!wasLocked\) UtilsLib\.tExchange/
@custom:assert ND_INV
@custom:ghost ndLk = liquidationLocked(ndId, ndUser)
@custom:ghost ndDebt2 = position[ndId][ndUser].debt
@custom:ghost ndBm2 = position[ndId][ndUser].collateralBitmap
@custom:ghost ndInv2 = ND_INV

== statement Midnight.take /require\(liquidationLocked\(id, seller\) \|\| isHealthy/
@custom:assert !ND_SELLER ==> liquidationLocked(ndId, ndUser) == ndLk

== statement Midnight.take /return \(buyerAssets, sellerAssets\);/
@custom:assert ND_SELLER ==> (liquidationLocked(id, seller) || position[id][seller].collateralBitmap != 0 || position[id][seller].debt == 0)
@custom:assert ndInv2 && position[ndId][ndUser].debt == ndDebt2 && position[ndId][ndUser].collateralBitmap == ndBm2
@custom:assert !ND_SELLER ==> liquidationLocked(ndId, ndUser) == ndLk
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

# liquidate: a position left without collateral had exactly the liquidated collateral, all of it
# seized, and the repaid units cover the debt left after the bad debt (Certora's preserved block:
# MonotoneD and InverseUpDown of mulDivUp/mulDivDown, broadcast on MidnightNoDebt).
@define ND_LIQ (ndId == id && ndUser == borrower && position[id][borrower].collateralBitmap == 0)
== statement Midnight.liquidate /if \(badDebt > 0\) \{/
@custom:ghost ndB0 = _position.collateralBitmap
@custom:ghost ndC0 = collateralIndex < 128 ? _position.collateral[collateralIndex] : 0
@custom:assert _position.collateralBitmap == (1 << collateralIndex) ==> badDebt == (originalDebt > NDC_VAL ? originalDebt - NDC_VAL : 0)

== statement Midnight.liquidate /address payer = callback != address\(0\) \? callback : msg\.sender;/
@custom:assert ND_LIQ ==> ndB0 != 0
@custom:use LiqSpec.onlyBitIf(ndB0, position[id][borrower].collateralBitmap, collateralIndex)
@custom:assert ND_LIQ ==> collateralIndex < 128 && ndB0 == (1 << collateralIndex)
@custom:assert ND_LIQ ==> seizedAssets == ndC0 && seizedAssets > 0
@custom:assert ND_LIQ ==> repaidUnits >= UtilsLib.mulDivUp(UtilsLib.mulDivUp(ndC0, liquidatedCollatPrice, ORACLE_PRICE_SCALE), WAD, maxLif(market.collateralParams[collateralIndex].lltv, market.collateralParams[collateralIndex].liquidationCursor))
@custom:assert ND_LIQ ==> position[id][borrower].debt == 0

# The repaid units cover the seized collateral's bad-debt term (VAL): one mulDiv step per assert,
# each an instance of a proved lemma (MonotoneD, InverseUpDown, MonotoneA), inside the seizing branch
# where lif is in scope and every numerator is bounded (repaidUnits < 2^128, lif <= maxLif <= WAD^2).
@define ND_H (ndId == id && ndUser == borrower && _position.collateralBitmap == 0 && ndB0 != 0)
@define ND_X UtilsLib.mulDivUp(ndC0, liquidatedCollatPrice, ORACLE_PRICE_SCALE)
@define ND_A UtilsLib.mulDivDown(repaidUnits, lif, WAD)
== statement Midnight.liquidate /_position\.debt -= UtilsLib\.toUint128\(repaidUnits\);/
@custom:assert ND_H ==> seizedAssets == ndC0 && _maxLif <= WAD * WAD && lif <= _maxLif && lif >= WAD
@custom:assert ND_H && old(seizedAssets) > 0 ==> repaidUnits >= UtilsLib.mulDivUp(ND_X, WAD, _maxLif)
@custom:assert ND_H && old(seizedAssets) == 0 ==> ND_X <= ND_A
@custom:assert ND_H && old(seizedAssets) == 0 ==> UtilsLib.mulDivUp(ND_X, WAD, _maxLif) <= UtilsLib.mulDivUp(ND_X, WAD, lif)
@custom:assert ND_H && old(seizedAssets) == 0 ==> UtilsLib.mulDivUp(ND_X, WAD, lif) <= UtilsLib.mulDivUp(ND_A, WAD, lif)
@custom:assert ND_H && old(seizedAssets) == 0 ==> UtilsLib.mulDivUp(ND_A, WAD, lif) <= repaidUnits
@custom:assert ND_H ==> repaidUnits >= UtilsLib.mulDivUp(ND_X, WAD, _maxLif)
