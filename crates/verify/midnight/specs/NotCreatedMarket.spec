# NotCreatedMarket.spec (certora/specs/NotCreatedMarket.spec): every field of a market that is not
# created (tickSpacing == 0) and of its positions is zero. The two rules on updatePositionView and
# isHealthy are ensures of wrappers in harness/AuthHarness.sol (a contract on Midnight's own view
# functions would replace their bodies at internal calls).

@define NC(id) marketState[id].tickSpacing == 0

== contract Midnight
@custom:invariant forall bytes32 id :: NC(id) ==> marketState[id].totalUnits == 0
@custom:invariant forall bytes32 id :: NC(id) ==> marketState[id].withdrawable == 0
@custom:invariant forall bytes32 id :: NC(id) ==> marketState[id].settlementFeeCbp0 == 0 && marketState[id].settlementFeeCbp1 == 0 && marketState[id].settlementFeeCbp2 == 0 && marketState[id].settlementFeeCbp3 == 0 && marketState[id].settlementFeeCbp4 == 0 && marketState[id].settlementFeeCbp5 == 0 && marketState[id].settlementFeeCbp6 == 0
@custom:invariant forall bytes32 id :: NC(id) ==> marketState[id].continuousFee == 0
@custom:invariant forall bytes32 id :: NC(id) ==> marketState[id].continuousFeeCredit == 0
@custom:invariant forall bytes32 id :: NC(id) ==> marketState[id].lossFactor == 0
@custom:invariant forall bytes32 id, address u :: NC(id) ==> position[id][u].credit == 0
@custom:invariant forall bytes32 id, address u :: NC(id) ==> position[id][u].debt == 0
@custom:invariant forall bytes32 id, address u :: NC(id) ==> position[id][u].collateralBitmap == 0
@custom:invariant forall bytes32 id, address u :: NC(id) ==> position[id][u].pendingFee == 0
@custom:invariant forall bytes32 id, address u :: NC(id) ==> position[id][u].lastAccrual == 0
@custom:invariant forall bytes32 id, address u, uint256 i :: NC(id) && i < 128 ==> position[id][u].collateral[i] == 0
@custom:invariant forall bytes32 id, address u :: NC(id) ==> position[id][u].lastLossFactor == 0
