# Reentrancy and ReentrancyView (certora/specs/Reentrancy.spec, ReentrancyView.spec), run by
#   run-alt.sh Reentrancy -- --only CallsMidnight.<fn>
# Requires alt/ExternalCalls.spec's ghost ecG (#include): a ghost no code writes,
# havocked by every non-view external call, so ecG == old(ecG) at a statement
# proves no CALL ran before it in this frame.
#
# reentrancySafe: Certora flags an SSTORE/TSTORE after a CALL that followed a
# storage access (touchMarket, _updatePosition and tExchange excluded). Here
# every storage write statement of the entry points that make CALLs (and of
# touchMarket and _updatePosition, which Certora excludes) asserts that no CALL
# ran before it: every write precedes every CALL. tExchange is excluded as by
# Certora. The write statements are listed by hand (each assignment to a state
# variable in those functions; see PORT.md).
#
# reentrancyViewSafe: Certora flags a store after a STATICCALL that followed a
# store (touchMarket and _updatePosition excluded). rvStore records a store,
# rvStatic a STATICCALL after one: the view calls are the ratifier, the enter
# gate (counted whenever it is set, before take's first write), the oracles (in
# isHealthy's and liquidate's loops and supplyCollateral) and the liquidator gate.
# The flags start right after touchMarket, whose stores Certora excludes too (its
# loop's havoc would otherwise reach the ghosts).
#include alt/ExternalCalls.spec
#targets harness/CallsMidnight.sol

== contract Midnight
@custom:ghost bool rvStore
@custom:ghost bool rvStatic

== statement Midnight.take /require\(_marketState.lossFactor < type\(uint128\).max, MarketLossFactorMaxedOut\(\)\);/
@custom:ghost rvStore = false
@custom:ghost rvStatic = false
== statement Midnight.take /require\(IRatifier\(offer.ratifier\).isRatified/
@custom:ghost rvStatic = rvStatic || rvStore
== statement Midnight.take /bool wasLocked = UtilsLib.tExchange\(/
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.take /if \(!wasLocked\) UtilsLib.tExchange/
# Only CALLs (callbacks, transfers) ran since the last check; their callees'
# frames are not Midnight's (Certora's hooks do not see them either), but they
# havoc the flags: restore rvStatic, then the store is checked as the others.
@custom:ghost rvStatic = false
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.isHealthy /maxDebt \+= _position.collateral\[i\]/
@custom:ghost rvStatic = rvStatic || rvStore

== statement Midnight.supplyCollateral /address collateralToken = market.collateralParams\[collateralIndex\].token;/
@custom:ghost rvStore = false
@custom:ghost rvStatic = false
== statement Midnight.supplyCollateral /IOracle\(market.collateralParams\[collateralIndex\].oracle\).price\(\);/
@custom:ghost rvStatic = rvStatic || rvStore
== statement Midnight.withdrawCollateral /address collateralToken = market.collateralParams\[collateralIndex\].token;/
@custom:ghost rvStore = false
@custom:ghost rvStatic = false
== statement Midnight.liquidate /MarketState storage _marketState = marketState\[id\];/
@custom:ghost rvStore = false
@custom:ghost rvStatic = false
== statement Midnight.liquidate /uint256 maxDebt;/
# the liquidator gate's view call, in the require just above
@custom:ghost rvStatic = rvStatic || (rvStore && market.liquidatorGate != address(0))
== statement Midnight.liquidate /if \(i == collateralIndex\) liquidatedCollatPrice = price;/
@custom:ghost rvStatic = rvStatic || rvStore

== statement Midnight.claimSettlementFee /claimableSettlementFee\[token\] -= amount;/
@custom:assert ecG == old(ecG)
== statement Midnight.claimContinuousFee /_marketState\.continuousFeeCredit -= /
@custom:assert ecG == old(ecG)
== statement Midnight.claimContinuousFee /_marketState\.totalUnits -= /
@custom:assert ecG == old(ecG)
== statement Midnight.claimContinuousFee /_marketState\.withdrawable -= /
@custom:assert ecG == old(ecG)
== statement Midnight.take /buyerPos\.debt -= /
@custom:ghost rvStatic = rvStatic || (rvStore && offer.market.enterGate != address(0))
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.take /buyerPos\.pendingFee \+= /
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.take /buyerPos\.credit \+= /
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.take /sellerPos\.pendingFee -= /
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.take /sellerPos\.credit -= /
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.take /sellerPos\.debt \+= /
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.take /_marketState\.totalUnits =/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.take /claimableSettlementFee\[offer\.market\.loanToken\] \+= /
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.take /consumed\[offer\.maker\]\[offer\.group\] = /
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.withdraw /_position\.pendingFee -= pendingFeeDecrease;/
@custom:assert ecG == old(ecG)
== statement Midnight.withdraw /_position\.credit -= /
@custom:assert ecG == old(ecG)
== statement Midnight.withdraw /_marketState\.withdrawable -= /
@custom:assert ecG == old(ecG)
== statement Midnight.withdraw /_marketState\.totalUnits -= /
@custom:assert ecG == old(ecG)
== statement Midnight.repay /position\[id\]\[onBehalf\]\.debt -= /
@custom:assert ecG == old(ecG)
== statement Midnight.repay /marketState\[id\]\.withdrawable \+= /
@custom:assert ecG == old(ecG)
== statement Midnight.supplyCollateral /_position\.collateralBitmap = newCollateralBitmap;/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.supplyCollateral /_position\.collateral\[collateralIndex\] = UtilsLib\.toUint128\(oldCollateral \+ assets\);/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.withdrawCollateral /_position\.collateral\[collateralIndex\] = UtilsLib\.toUint128\(newCollateral\);/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.withdrawCollateral /_position\.collateralBitmap = _position\.collateralBitmap\.clearBit\(collateralIndex\);/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.liquidate /_position\.debt -= uint128\(badDebt\);/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.liquidate /_marketState\.lossFactor = UtilsLib\.toUint128\(/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.liquidate /_marketState\.totalUnits -= UtilsLib\.toUint128\(badDebt\);/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.liquidate /_marketState\.continuousFeeCredit = _lossFactor/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.liquidate /_position\.collateral\[collateralIndex\] = newCollateral;/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.liquidate /_position\.collateralBitmap = _position\.collateralBitmap\.clearBit\(collateralIndex\);/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.liquidate /_marketState\.withdrawable \+= /
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.liquidate /_position\.debt -= UtilsLib\.toUint128\(repaidUnits\);/
@custom:assert ecG == old(ecG)
@custom:assert !rvStatic
@custom:ghost rvStore = true
== statement Midnight.touchMarket /_marketState\.tickSpacing = DEFAULT_TICK_SPACING;/
@custom:assert ecG == old(ecG)
== statement Midnight.touchMarket /_marketState\.settlementFeeCbp0 = /
@custom:assert ecG == old(ecG)
== statement Midnight.touchMarket /_marketState\.settlementFeeCbp1 = /
@custom:assert ecG == old(ecG)
== statement Midnight.touchMarket /_marketState\.settlementFeeCbp2 = /
@custom:assert ecG == old(ecG)
== statement Midnight.touchMarket /_marketState\.settlementFeeCbp3 = /
@custom:assert ecG == old(ecG)
== statement Midnight.touchMarket /_marketState\.settlementFeeCbp4 = /
@custom:assert ecG == old(ecG)
== statement Midnight.touchMarket /_marketState\.settlementFeeCbp5 = /
@custom:assert ecG == old(ecG)
== statement Midnight.touchMarket /_marketState\.settlementFeeCbp6 = /
@custom:assert ecG == old(ecG)
== statement Midnight.touchMarket /_marketState\.continuousFee = /
@custom:assert ecG == old(ecG)
== statement Midnight._updatePosition /_position\.credit = newCredit;/
@custom:assert ecG == old(ecG)
== statement Midnight._updatePosition /_position\.lastLossFactor = /
@custom:assert ecG == old(ecG)
== statement Midnight._updatePosition /_position\.pendingFee = newPendingFee;/
@custom:assert ecG == old(ecG)
== statement Midnight._updatePosition /_position\.lastAccrual = /
@custom:assert ecG == old(ecG)
== statement Midnight._updatePosition /marketState\[id\]\.continuousFeeCredit \+= /
@custom:assert ecG == old(ecG)
