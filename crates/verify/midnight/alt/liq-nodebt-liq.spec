#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sumliq.spec
#targets harness/Liq.sol
# NoDebtWithoutCollateral's strong invariant (harness/Liq.sol MidnightNoDebt) in liquidate, run with
# --only MidnightNoDebt.liquidate, from alt/liq-sumliq.spec's liquidateRealizesBadDebt: at the
# collateral transfer the liquidated position's debt is at most the bad-debt loop's sum over its
# bitmap, which is 0 for an empty bitmap (LiqSpec.zeroSum). That rule holds with the prices fixed;
# here LiqSpec.fixedPrices() is assumed in liquidate, which restricts no execution: fixedPrices and
# priceOf are uninterpreted and appear only in the price assumes of liquidate's loop, where nothing
# changes state between the price() reads, so the reads answer as a function of the oracle (view
# calls with nothing in between answer alike, the verifier's own model) and an interpretation with
# fixedPrices() true and priceOf the answers always exists. (lsId, lsUser) and (ndId, ndUser) are
# all ghosts nothing writes; assuming the first pair equal to the second only names the position.
== contract Midnight
@custom:ghost bytes32 ndId
@custom:ghost address ndUser

== statement Midnight.liquidate /require\(repaidUnits == 0 \|\| seizedAssets == 0, InconsistentInput\(\)\);/
@custom:assume LiqSpec.fixedPrices()
@custom:assume lsId == ndId && lsUser == ndUser

== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
@custom:use LiqSpec.zeroSum(LS_PS, position[ndId][ndUser].collateral, 128, true)
@custom:assert ndId == id && ndUser == borrower && position[ndId][ndUser].collateralBitmap == 0 ==> position[ndId][ndUser].debt == 0
@custom:assert (ndId != id || ndUser != borrower) ==> position[ndId][ndUser].debt == old(position[ndId][ndUser].debt) && position[ndId][ndUser].collateralBitmap == old(position[ndId][ndUser].collateralBitmap) && liquidationLocked(ndId, ndUser) == old(liquidationLocked(ndId, ndUser))
