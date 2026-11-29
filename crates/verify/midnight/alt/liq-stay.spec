#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sum.spec
#targets src/Midnight.sol
# Healthiness.stayHealthyOrLocked and RealizableBadDebt.realizableBadDebtCannotIncrease over the
# entry points that write a position's debt, collateral, collateral bitmap or liquidation lock
# (take, repay, supplyCollateral, withdrawCollateral; liquidate has its own rules), run with
# --only Midnight.<fn>. Every other entry point writes none of them (syntactic; OnlyAuthorizedCanChange
# proves debt and collateral writes only there, MidnightLock that every lock is kept), so health and
# realizable bad debt are unchanged; multicall reenters entry points that each keep the property.
# Frame form: asserted at each function's first non-view external call (all of its writes done
# before), except take's seller, asserted at take's exit. (stId, stUser, stK) are ghosts nothing
# writes, so the claims are for every position (and index). isHealthy's contract with the prices
# fixed is alt/liq-sum.spec's (proved there). S(up) is LiqSpec.sum over the position's bitmap at the
# fixed prices: health is "locked or debt == 0 or debt <= S(false)", the realizable bad debt
# "debt - S(true) floored at 0".

@define ST_MAX 115792089237316195423570985008687907853269984665640564039457584007913129639935
@define ST_P position[stId][stUser]
@define ST_K (stK % 128)
@define ST_SD(ps) LiqSpec.sum(ps, position[stId][stUser].collateral, position[stId][stUser].collateralBitmap, 128, false)
@define ST_SU(ps) LiqSpec.sum(ps, position[stId][stUser].collateral, position[stId][stUser].collateralBitmap, 128, true)
@define ST_H(ps) (liquidationLocked(stId, stUser) || position[stId][stUser].debt == 0 || position[stId][stUser].debt <= ST_SD(ps))
@define ST_R(ps) (position[stId][stUser].debt > ST_SU(ps) ? position[stId][stUser].debt - ST_SU(ps) : 0)
@define ST_LOCK_KEPT liquidationLocked(stId, stUser) == old(liquidationLocked(stId, stUser))
@define ST_FRAME (ST_P.debt == old(ST_P.debt) && ST_P.collateralBitmap == old(ST_P.collateralBitmap) && ST_P.collateral[ST_K] == old(ST_P.collateral[ST_K]) && ST_LOCK_KEPT)
@define ST_CREATED forall uint256 k :: k < market.collateralParams.length ==> market.collateralParams[k].lltv <= WAD && market.collateralParams[k].liquidationCursor < WAD

== contract Midnight
@custom:spec-import ../harness/LiqSeize.sol
@custom:ghost bytes32 stId
@custom:ghost address stUser
@custom:ghost uint256 stK

# repay: only onBehalf's debt, and only down.
== statement Midnight.repay /if \(callback != address\(0\)\) \{/
@custom:assert !(stId == id && stUser == onBehalf) ==> ST_FRAME
@custom:assert stId == id && stUser == onBehalf ==> ST_P.debt <= old(ST_P.debt) && ST_P.collateralBitmap == old(ST_P.collateralBitmap) && ST_P.collateral[ST_K] == old(ST_P.collateral[ST_K]) && ST_LOCK_KEPT
@custom:assert LiqSpec.fixedPrices() && stId == id && stUser == onBehalf ==> ST_SD(market.collateralParams) == old(ST_SD(market.collateralParams)) && ST_SU(market.collateralParams) == old(ST_SU(market.collateralParams))
@custom:assert LiqSpec.fixedPrices() && stId == id && stUser == onBehalf ==> (old(ST_H(market.collateralParams)) ==> ST_H(market.collateralParams))
@custom:assert LiqSpec.fixedPrices() && stId == id && stUser == onBehalf ==> ST_R(market.collateralParams) <= old(ST_R(market.collateralParams))

# supplyCollateral: onBehalf's collateral grows at collateralIndex, and its bit gets set if it was
# empty; both sums then do not decrease (LiqSeize.supplySum), where the supplied collateral's term is
# computable (ST_FIT*: where isHealthy, resp. the realizable bad debt, can be computed), or its bit
# was just set.
@define ST_PK LiqSpec.priceOf(market.collateralParams[collateralIndex].oracle)
@define ST_CK position[stId][stUser].collateral[collateralIndex]
@define ST_FITD (ST_CK * ST_PK <= ST_MAX && UtilsLib.mulDivDown(ST_CK, ST_PK, ORACLE_PRICE_SCALE) * market.collateralParams[collateralIndex].lltv <= ST_MAX)
@define ST_FITU (ST_CK * ST_PK + (ORACLE_PRICE_SCALE - 1) <= ST_MAX && UtilsLib.mulDivUp(ST_CK, ST_PK, ORACLE_PRICE_SCALE) * WAD + (maxLif(market.collateralParams[collateralIndex].lltv, market.collateralParams[collateralIndex].liquidationCursor) - 1) <= ST_MAX)
== statement Midnight.supplyCollateral /address collateralToken = market\.collateralParams\[collateralIndex\]\.token;/
# Created-market facts (CreatedMarkets.spec at creation; GAPS "created market facts").
@custom:assume ST_CREATED
== statement Midnight.supplyCollateral /SafeTransferLib\.safeTransferFrom\(collateralToken, msg\.sender/
@custom:use LiqSeize.supplySum(market.collateralParams, old(ST_P.collateral), ST_P.collateral, old(ST_P.collateralBitmap), ST_P.collateralBitmap, collateralIndex, false, ST_FITD)
@custom:use LiqSeize.supplySum(market.collateralParams, old(ST_P.collateral), ST_P.collateral, old(ST_P.collateralBitmap), ST_P.collateralBitmap, collateralIndex, true, ST_FITU)
@custom:assert !(stId == id && stUser == onBehalf) ==> ST_FRAME
@custom:assert stId == id && stUser == onBehalf ==> ST_P.debt == old(ST_P.debt) && ST_LOCK_KEPT
@custom:assert LiqSpec.fixedPrices() && stId == id && stUser == onBehalf && (ST_P.collateralBitmap != old(ST_P.collateralBitmap) || ST_FITD) ==> (old(ST_H(market.collateralParams)) ==> ST_H(market.collateralParams))
@custom:assert LiqSpec.fixedPrices() && stId == id && stUser == onBehalf && (ST_P.collateralBitmap != old(ST_P.collateralBitmap) || ST_FITU) ==> ST_R(market.collateralParams) <= old(ST_R(market.collateralParams))

# withdrawCollateral: onBehalf ends healthy (isHealthy is required), hence without realizable bad
# debt (healthyHasNoRealizableBadDebt); every other position is untouched.
== statement Midnight.withdrawCollateral /SafeTransferLib\.safeTransfer\(collateralToken, receiver, assets\);/
@custom:assert !(stId == id && stUser == onBehalf) ==> ST_FRAME
@custom:assert LiqSpec.fixedPrices() && stId == id && stUser == onBehalf ==> ST_P.debt == 0 || ST_P.debt <= ST_SD(market.collateralParams)
@custom:assert LiqSpec.fixedPrices() && stId == id && stUser == onBehalf ==> ST_H(market.collateralParams)

# take: before the first callback the buyer's debt only went down and the seller is locked; every
# other position is untouched. At the exit the seller is locked or healthy (the code's require), and
# a seller unlocked on entry ends unlocked and healthy (so without realizable bad debt). (That every
# lock is as on entry is MidnightLock's call-stable relation.)
@define ST_BUYER (stId == id && stUser == buyer)
@define ST_SELLER (stId == id && stUser == seller)
@define ST_TPS offer.market.collateralParams
== statement Midnight.take /if \(buyerCallback != address\(0\)\) \{/
@custom:assert !ST_BUYER && !ST_SELLER ==> ST_FRAME
@custom:assert ST_BUYER ==> ST_P.debt <= old(ST_P.debt) && ST_P.collateralBitmap == old(ST_P.collateralBitmap) && ST_P.collateral[ST_K] == old(ST_P.collateral[ST_K]) && ST_LOCK_KEPT
@custom:assert ST_SELLER ==> liquidationLocked(stId, stUser) && ST_P.collateralBitmap == old(ST_P.collateralBitmap) && ST_P.collateral[ST_K] == old(ST_P.collateral[ST_K])
@custom:assert LiqSpec.fixedPrices() && ST_BUYER ==> ST_SD(ST_TPS) == old(ST_SD(ST_TPS)) && ST_SU(ST_TPS) == old(ST_SU(ST_TPS))
@custom:assert LiqSpec.fixedPrices() && ST_BUYER ==> (old(ST_H(ST_TPS)) ==> ST_H(ST_TPS)) && ST_R(ST_TPS) <= old(ST_R(ST_TPS))
@custom:assert ST_SELLER ==> ST_H(ST_TPS)
@custom:assert ST_SELLER ==> wasLocked == old(liquidationLocked(stId, stUser))

== statement Midnight.take /return \(buyerAssets, sellerAssets\);/
@custom:assert ST_SELLER && !wasLocked ==> !liquidationLocked(stId, stUser)
@custom:assert LiqSpec.fixedPrices() && ST_SELLER && !wasLocked ==> ST_P.debt == 0 || ST_P.debt <= ST_SD(ST_TPS)
@custom:assert LiqSpec.fixedPrices() && ST_SELLER ==> ST_H(ST_TPS)
# wasLocked is the seller's lock on entry (asserted at the first callback), so a seller unlocked on
# entry ends unlocked and healthy. (Stated with old() at the exit, the same claim comes back without
# a reason from the solver; see GAPS.)
