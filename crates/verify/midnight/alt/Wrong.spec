# Deliberately wrong variants of the calls-area properties (non-vacuity): every
# function below must FAIL here (run-alt.sh Wrong). Each variant names the
# property it shadows.
#include alt/ExternalCalls.spec
#targets harness/CallsMidnight.sol

== statement SafeTransferLib.safeTransferFrom /token.call\(abi.encodeCall\(IERC20.transferFrom/
@custom:assume !CallsKnobs.transferFromReverts()
== statement SafeTransferLib.safeTransfer /token.call\(abi.encodeCall\(IERC20.transfer,/
@custom:assume !CallsKnobs.transferReverts()
== statement Midnight.supplyCollateral /uint128 newCollateralBitmap = /
@custom:assume market.collateralParams[collateralIndex].oracle != CallsKnobs.revertingOracle()

# transferRevertPropagation: withdraw never pulls, so a reverting transferFrom does not stop it.
== function Midnight.withdraw
@custom:ensures !CallsKnobs.transferFromReverts()
# withdrawCalls: the final transfer is a CALL.
@custom:ensures ecG == old(ecG)
# transferFromRevertPropagation: repay never sends.
== function Midnight.repay
@custom:ensures !CallsKnobs.transferReverts()
# oracleRevertCausesCollatActivationRevert without its activation guard.
== statement Midnight.supplyCollateral /_position.collateral\[collateralIndex\] = UtilsLib.toUint128\(oldCollateral \+ assets\);/
@custom:assert market.collateralParams[collateralIndex].oracle != CallsKnobs.revertingOracle()
# transferRevertPropagationFlashLoan without tokens.length > 0.
== function Midnight.flashLoan
@custom:ensures !CallsKnobs.transferReverts()
# otherEntryPointsOnlyPullFromCaller: repay's payer may be the callback.
== statement Midnight.repay /SafeTransferLib.safeTransferFrom\(market.loanToken, payer, address\(this\), units\)/
@custom:assert payer == msg.sender
# claimContinuousFee never pulls.
== function Midnight.claimContinuousFee
@custom:ensures !CallsKnobs.transferFromReverts()
