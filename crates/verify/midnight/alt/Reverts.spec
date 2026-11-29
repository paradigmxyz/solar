# Reverts (certora/specs/Reverts.spec, confs/Reverts.conf), run by
#   MIDNIGHT_OUT=... run-alt.sh Reverts -- --only CallsMidnightReverts.<fn>
# Certora routes oracles, gates, callbacks and transfers through CVL summaries
# with ghost knobs. Here the knobs are the opaque CallsKnobs functions and the
# summaries are statement assumptions at the call sites and interface ensures:
# a path through a reverting call ends there, as the EVM ends it. Certora's
# callbacks are pure (no state change); here they reenter anything (state is
# havocked after each non-view external call), so post-callback claims are
# made where the state they speak of is last written (see PORT.md).
#include specs/Math.spec
#targets harness/CallsMidnightReverts.sol harness/CallsBitLemmas.sol

@define REV_BIT(b, k) CallsBitLemmas.bitOf(b, k)
# Every activated collateral of bitmap b has a market entry whose oracle is not o.
# The knob index K (Certora's revertingCollateralIndex, a rule parameter): if it is
# activated in bitmap b, market m has an entry K whose oracle is not o.
@define REV_K CallsKnobs.revertingIndex()
@define REV_ALL_NOT(b, m, o) (REV_K < 128 && REV_BIT(b, REV_K) ==> REV_K < m.collateralParams.length && m.collateralParams[REV_K].oracle != o)

# ---------------------------------------------------------------- oracles

# UtilsLib.clearBit opaque with its exact contract; CallsBitLemmas.clearBitKeeps
# (proved by revealing it) gives the loops' step: bit K survives clearing another bit.
== statement Midnight.isHealthy /return maxDebt >= _debt;/
@custom:use CallsBitLemmas.bitOfZero(REV_K)
== statement Midnight.liquidate /if \(badDebt > 0\) \{/
@custom:use CallsBitLemmas.bitOfZero(REV_K)
== statement Midnight.isHealthy /_collateralBitmap = _collateralBitmap.clearBit\(i\);/
@custom:use CallsBitLemmas.clearBitKeeps(_collateralBitmap, i, REV_K)
== statement Midnight.liquidate /_collateralBitmap = _collateralBitmap.clearBit\(i\);/
@custom:use CallsBitLemmas.clearBitKeeps(_collateralBitmap, i, REV_K)
== statement Midnight.withdrawCollateral /_position.collateralBitmap = _position.collateralBitmap.clearBit\(collateralIndex\);/
@custom:use CallsBitLemmas.clearBitKeeps(_position.collateralBitmap, collateralIndex, REV_K)
== function UtilsLib.clearBit
@custom:opaque
@custom:ensures result == clearBit(bitmap, bit)
== statement UtilsLib.clearBit /return uint128\(bitmap & ~\(1 << bit\)\);/
@custom:reveal clearBit(bitmap, bit)

== statement Midnight.isHealthy /maxDebt \+= _position.collateral\[i\]/
# price() of the reverting oracle reverts; the zero oracles return 0.
@custom:assume collateralParam.oracle != CallsKnobs.revertingOracle()
@custom:assume collateralParam.oracle == CallsKnobs.zeroOracle() || CallsKnobs.allOraclesZero() ==> price == 0

== statement Midnight.liquidate /if \(i == collateralIndex\) liquidatedCollatPrice = price;/
@custom:assume _collateralParam.oracle != CallsKnobs.revertingOracle()
@custom:assume _collateralParam.oracle == CallsKnobs.zeroOracle() || CallsKnobs.allOraclesZero() ==> price == 0

== statement Midnight.supplyCollateral /uint128 newCollateralBitmap = /
@custom:assume market.collateralParams[collateralIndex].oracle != CallsKnobs.revertingOracle()

== statement Midnight.isHealthy /while \(_collateralBitmap != 0\)/
@custom:invariant REV_K < 128 && REV_BIT(_collateralBitmap, REV_K) ==> REV_BIT(_position.collateralBitmap, REV_K)
@custom:invariant REV_K < 128 && REV_BIT(_position.collateralBitmap, REV_K) && !REV_BIT(_collateralBitmap, REV_K) ==> REV_K < market.collateralParams.length && market.collateralParams[REV_K].oracle != CallsKnobs.revertingOracle()
@custom:invariant CallsKnobs.allOraclesZero() ==> maxDebt == 0

== function Midnight.isHealthy
# oracleRevertCausesIsHealthyRevert: with debt, isHealthy returns only if no
# activated collateral uses the reverting oracle.
@custom:ensures position[id][borrower].debt > 0 ==> REV_ALL_NOT(position[id][borrower].collateralBitmap, market, CallsKnobs.revertingOracle())
# oracleZeroCausesIsHealthyReturnFalse (Certora also assumes bitmap != 0).
@custom:ensures CallsKnobs.allOraclesZero() && position[id][borrower].debt > 0 ==> !result

== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant REV_K < 128 && REV_BIT(_collateralBitmap, REV_K) ==> REV_BIT(_position.collateralBitmap, REV_K)
@custom:invariant REV_K < 128 && REV_BIT(_position.collateralBitmap, REV_K) && !REV_BIT(_collateralBitmap, REV_K) ==> REV_K < market.collateralParams.length && market.collateralParams[REV_K].oracle != CallsKnobs.revertingOracle()
@custom:invariant collateralIndex < market.collateralParams.length && market.collateralParams[collateralIndex].oracle == CallsKnobs.zeroOracle() ==> liquidatedCollatPrice == 0
@custom:invariant collateralIndex >= market.collateralParams.length ==> liquidatedCollatPrice == 0

== statement Midnight.liquidate /if \(badDebt > 0\) \{/
# oracleRevertCausesLiquidateRevert: past the price loop (and the
# liquidatability check), no activated collateral uses the reverting oracle.
@custom:assert REV_ALL_NOT(_position.collateralBitmap, market, CallsKnobs.revertingOracle())

== function Midnight.liquidate
# oracleZeroCausesLiquidateWithRepaidRevert: with repaid units as input, a
# zero price of the liquidated collateral's oracle reverts.
@custom:ensures old(seizedAssets) == 0 && old(repaidUnits) > 0 ==> collateralIndex < market.collateralParams.length && market.collateralParams[collateralIndex].oracle != CallsKnobs.zeroOracle()
# liquidatorGateBlocksLiquidation
@custom:ensures !(CallsKnobs.liquidatorGateBlocks() && market.liquidatorGate != address(0))
# transferFromRevertPropagation, transferRevertPropagation (liquidate)
@custom:ensures !CallsKnobs.transferFromReverts() && !CallsKnobs.transferReverts()
# callbackRevertOrBadReturnCausesLiquidateRevert
@custom:ensures callback != address(0) ==> !CallsKnobs.callbackBad()

== statement Midnight.supplyCollateral /_position.collateral\[collateralIndex\] = UtilsLib.toUint128\(oldCollateral \+ assets\);/
# oracleRevertCausesCollatActivationRevert
@custom:assert oldCollateral == 0 && assets > 0 ==> market.collateralParams[collateralIndex].oracle != CallsKnobs.revertingOracle()

== function Midnight.supplyCollateral
# transferFromRevertPropagation (supplyCollateral, for any assets)
@custom:ensures !CallsKnobs.transferFromReverts()

== contract Midnight
@custom:ghost uint128 revBitmap0
== statement Midnight.withdrawCollateral /uint256 newCollateral = _position.collateral\[collateralIndex\] - assets;/
# the bitmap before withdrawCollateral changes it (no non-view call before the emit)
@custom:ghost revBitmap0 = _position.collateralBitmap
== statement Midnight.withdrawCollateral /emit EventsLib.WithdrawCollateral\(/
# oracleRevertCausesWithdrawCollateralRevert: with debt, past the health check
# no activated collateral uses the reverting oracle (the bitmap now is the old
# one with at most collateralIndex cleared).
@custom:assert _position.debt > 0 ==> REV_ALL_NOT(_position.collateralBitmap, market, CallsKnobs.revertingOracle())
@custom:assert REV_K != collateralIndex && REV_K < 128 && REV_BIT(revBitmap0, REV_K) ==> REV_BIT(_position.collateralBitmap, REV_K)
# oracleZeroPreventsWithdrawCollateralWhenBorrowerHasDebt
@custom:assert CallsKnobs.allOraclesZero() ==> _position.debt == 0

== function Midnight.withdrawCollateral
# transferRevertPropagation (withdrawCollateral)
@custom:ensures !CallsKnobs.transferReverts()

# ---------------------------------------------------------------- take

== contract Midnight
@custom:ghost uint128 revCreditB
@custom:ghost uint128 revCreditS
@custom:ghost uint128 revDebtB
@custom:ghost uint128 revDebtS
== statement Midnight.take /Position storage buyerPos = position\[id\]\[buyer\];/
# buyer's and seller's positions as take found them (touchMarket and the view
# calls before this point leave positions alone); take writes no other position.
@custom:ghost revCreditB = position[id][buyer].credit
@custom:ghost revCreditS = position[id][seller].credit
@custom:ghost revDebtB = position[id][buyer].debt
@custom:ghost revDebtS = position[id][seller].debt
== statement Midnight.take /bool wasLocked = UtilsLib.tExchange\(/
# enterGateBlocksCreditIncrease, enterGateBlocksDebtIncrease: when the enter
# gate refuses, neither the buyer's nor the seller's position (the only ones
# take writes) gained credit (debt) in this frame,
# checked after take's last position write and before its callbacks.
@custom:assert CallsKnobs.creditGateBlocks() && offer.market.enterGate != address(0) ==> position[id][buyer].credit <= revCreditB && position[id][seller].credit <= revCreditS
@custom:assert CallsKnobs.debtGateBlocks() && offer.market.enterGate != address(0) ==> position[id][buyer].debt <= revDebtB && position[id][seller].debt <= revDebtS

== statement Midnight.take /return \(buyerAssets, sellerAssets\);/
# oracleRevertPreventsTakeWhenSellerHasDebt, oracleZeroPreventsTakeWhenSellerHasDebt
# (Certora: seller not liquidation-locked before take; here: wasLocked false).
@custom:assert !wasLocked && position[id][seller].debt > 0 ==> REV_ALL_NOT(position[id][seller].collateralBitmap, offer.market, CallsKnobs.revertingOracle())
@custom:assert !wasLocked && CallsKnobs.allOraclesZero() ==> position[id][seller].debt == 0

== function Midnight.take
# transferFromRevertPropagation (take)
@custom:ensures !CallsKnobs.transferFromReverts()
# callbackRevertOrBadReturnCausesTakeRevert: the ratifier is always called, so
# no take returns when callbacks answer badly (Certora also assumes a nonzero
# callback or ratifier).
@custom:ensures !CallsKnobs.callbackBad()

# ---------------------------------------------------------------- transfers and callbacks

== statement SafeTransferLib.safeTransferFrom /token.call\(abi.encodeCall\(IERC20.transferFrom/
@custom:assume !CallsKnobs.transferFromReverts()

== statement SafeTransferLib.safeTransfer /token.call\(abi.encodeCall\(IERC20.transfer,/
@custom:assume !CallsKnobs.transferReverts()

== function IEnterGate.canIncreaseCredit
@custom:ensures CallsKnobs.creditGateBlocks() ==> !result
== function IEnterGate.canIncreaseDebt
@custom:ensures CallsKnobs.debtGateBlocks() ==> !result
== function ILiquidatorGate.canLiquidate
@custom:ensures CallsKnobs.liquidatorGateBlocks() ==> !result

== function IBuyCallback.onBuy
@custom:ensures CallsKnobs.callbackBad() ==> result != CALLBACK_SUCCESS
== function ISellCallback.onSell
@custom:ensures CallsKnobs.callbackBad() ==> result != CALLBACK_SUCCESS
== function IRepayCallback.onRepay
@custom:ensures CallsKnobs.callbackBad() ==> result != CALLBACK_SUCCESS
== function ILiquidateCallback.onLiquidate
@custom:ensures CallsKnobs.callbackBad() ==> result != CALLBACK_SUCCESS
== function IFlashLoanCallback.onFlashLoan
@custom:ensures CallsKnobs.callbackBad() ==> result != CALLBACK_SUCCESS
== function IRatifier.isRatified
@custom:ensures CallsKnobs.callbackBad() ==> result != CALLBACK_SUCCESS

== function Midnight.repay
# transferFromRevertPropagation (repay)
@custom:ensures !CallsKnobs.transferFromReverts()
# callbackRevertOrBadReturnCausesRepayRevert
@custom:ensures callback != address(0) ==> !CallsKnobs.callbackBad()

== function Midnight.withdraw
@custom:ensures !CallsKnobs.transferReverts()
== function Midnight.claimSettlementFee
@custom:ensures !CallsKnobs.transferReverts()
== function Midnight.claimContinuousFee
@custom:ensures !CallsKnobs.transferReverts()

== statement Midnight.flashLoan /for \(uint256 i = 0; i < tokens.length; i\+\+\) \{/#1
@custom:invariant i == 0 || !CallsKnobs.transferReverts()
== statement Midnight.flashLoan /for \(uint256 i = 0; i < tokens.length; i\+\+\) \{/#2
@custom:invariant tokens.length == 0 || !CallsKnobs.transferReverts()
@custom:invariant i == 0 || !CallsKnobs.transferFromReverts()
== function Midnight.flashLoan
# transferRevertPropagationFlashLoan, transferFromRevertPropagationFlashLoan
@custom:ensures tokens.length > 0 ==> !CallsKnobs.transferReverts()
@custom:ensures tokens.length > 0 ==> !CallsKnobs.transferFromReverts()
# callbackRevertOrBadReturnCausesFlashLoanRevert (for any tokens length:
# the callback is always called)
@custom:ensures !CallsKnobs.callbackBad()
