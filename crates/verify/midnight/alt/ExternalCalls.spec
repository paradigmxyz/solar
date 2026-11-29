# ExternalCalls (certora/specs/ExternalCalls.spec, confs/ExternalCalls.conf), run by
#   run-alt.sh ExternalCalls -- --only CallsMidnight.<fn>
# Certora counts the CALLs, STATICCALLs and DELEGATECALLs each entry point
# executes with opcode hooks. solar-verify has no such hook, and a ghost counter
# is havocked by the next external call. What it does give: every non-view
# external call (and delegatecall) havocs every state variable, ghosts
# included. So ecG, a ghost no code writes, is unchanged between two points
# exactly when no non-view external call ran in between: asserting
# ecG == old(ecG) (or == a snapshot ecS taken after an expected call) proves the
# function makes no CALL outside the statements the rule expects. That each
# expected statement makes exactly one CALL to its target (SafeTransferLib's one
# token.call; one high-level call per callback statement), the STATICCALL
# claims and noOtherCall are structural (PORT.md).
#targets harness/CallsMidnight.sol

== contract Midnight
@custom:ghost uint256 ecG
@custom:ghost uint256 ecS

# withdrawCalls, claimSettlementFeeCalls, claimContinuousFeeCalls,
# supplyCollateralCalls, withdrawCollateralCalls: no CALL before the final transfer.
== statement Midnight.withdraw /SafeTransferLib.safeTransfer\(market.loanToken, receiver, units\);/
@custom:assert ecG == old(ecG)
== statement Midnight.claimSettlementFee /SafeTransferLib.safeTransfer\(token, receiver, amount\);/
@custom:assert ecG == old(ecG)
== statement Midnight.claimContinuousFee /SafeTransferLib.safeTransfer\(market.loanToken, receiver, amount\);/
@custom:assert ecG == old(ecG)
== statement Midnight.supplyCollateral /SafeTransferLib.safeTransferFrom\(collateralToken, msg.sender, address\(this\), assets\);/
@custom:assert ecG == old(ecG)
== statement Midnight.withdrawCollateral /SafeTransferLib.safeTransfer\(collateralToken, receiver, assets\);/
@custom:assert ecG == old(ecG)

# repayCalls: no CALL before the callback; the transferFrom follows it directly.
== statement Midnight.repay /if \(callback != address\(0\)\) \{/
@custom:assert ecG == old(ecG)

# liquidateCalls: no CALL before the collateral transfer; callback and
# transferFrom follow it directly.
== statement Midnight.liquidate /SafeTransferLib.safeTransfer\(market.collateralParams\[collateralIndex\].token, receiver, seizedAssets\);/
@custom:assert ecG == old(ecG)

# takeCalls: no CALL before the buyer callback; after the seller callback none
# (the final health check only view-calls oracles).
== statement Midnight.take /bool wasLocked = UtilsLib.tExchange\(/
@custom:assert ecG == old(ecG)
== statement Midnight.take /if \(!wasLocked\) UtilsLib.tExchange/
@custom:ghost ecS = ecG
== function Midnight.take
@custom:ensures ecS == ecG

# noExternalCall: the remaining non-view entry points make no CALL. (View
# functions cannot, by the type system; that they make no STATICCALL, except
# isHealthy, is structural.)
== function Midnight.setConfigurator
@custom:ensures ecG == old(ecG)
== function Midnight.setFeeSetter
@custom:ensures ecG == old(ecG)
== function Midnight.setFeeClaimer
@custom:ensures ecG == old(ecG)
== function Midnight.setTickSpacingSetter
@custom:ensures ecG == old(ecG)
== function Midnight.enableLltv
@custom:ensures ecG == old(ecG)
== function Midnight.enableLiquidationCursor
@custom:ensures ecG == old(ecG)
== function Midnight.setMarketTickSpacing
@custom:ensures ecG == old(ecG)
== function Midnight.setMarketSettlementFee
@custom:ensures ecG == old(ecG)
== function Midnight.setDefaultSettlementFee
@custom:ensures ecG == old(ecG)
== function Midnight.setMarketContinuousFee
@custom:ensures ecG == old(ecG)
== function Midnight.setDefaultContinuousFee
@custom:ensures ecG == old(ecG)
== function Midnight.setConsumed
@custom:ensures ecG == old(ecG)
== function Midnight.setIsAuthorized
@custom:ensures ecG == old(ecG)
== function Midnight.updatePosition
@custom:ensures ecG == old(ecG)
== statement Midnight.touchMarket /return id;/
@custom:assert ecG == old(ecG)
