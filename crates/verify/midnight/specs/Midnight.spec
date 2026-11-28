# Midnight.spec (certora/specs/Midnight.spec): Midnight's core accounting invariants and the
# input/output consistency of take and liquidate.
#
# sumDebt (a Certora Sstore hook) is the ghost mdSumDebt: every debt write is followed by a sync
# (AuthFrames.spec) that adds the change of that position's debt, read against its mirror aDebt.
# Certora's lastTimestamp hook is solar-verify's __time (the latest block.timestamp seen). Its
# maturityOfId ghost is mdMat, recorded when touchMarket creates a market; touchMarket then
# assumes mdMat[id] == market.maturity for the market it was given, which Certora's summaryToId
# also requires: ids are keccak256 of the market's encoding, so a market with a created id is the
# market that created it (see PORT.md).
# Two-state rules (monotonicity) are asserted per frame at the syncs, against the mirrors, which
# hold the value as of the frame's last consistent state.

# The user's credit and debt do not grow while the market's loss factor, as of the frame's last
# consistent state, is maxed out (creditAndDebtCannotIncreaseWhenLossFactorIsMaxed).
@define MD_MAXED_OK(id, u) (aLf[id] == type(uint128).max ==> position[id][u].credit <= aCredit[id][u] && position[id][u].debt <= aDebt[id][u])

== contract Midnight
@custom:ghost mapping(bytes32 => mathint) mdSumDebt
@custom:ghost mapping(bytes32 => uint256) mdMat
@custom:ghost mapping(bytes32 => uint128) aLf
# totalUnitsEqualsSumNegativeDebtPlusWithdrawable
@custom:invariant forall bytes32 id :: marketState[id].totalUnits == mdSumDebt[id] + marketState[id].withdrawable
# defaultContinuousFeeBoundedAll
@custom:invariant forall address t :: defaultContinuousFee[t] <= MAX_CONTINUOUS_FEE
# continuousFeeBounded
@custom:invariant forall bytes32 id :: marketState[id].continuousFee <= MAX_CONTINUOUS_FEE
# maturityBoundedById
@custom:invariant forall bytes32 id :: marketState[id].tickSpacing > 0 ==> mdMat[id] <= __time + 3153600000
# pendingContinuousFeeBoundedByCredit
@custom:invariant forall bytes32 id, address u :: position[id][u].pendingFee <= position[id][u].credit
# noRemainingContinuousFeeWithoutCredit
@custom:invariant forall bytes32 id, address u :: position[id][u].credit == 0 ==> position[id][u].pendingFee == 0
# lastLossFactorLeqMarketLossFactor
@custom:invariant forall bytes32 id, address u :: position[id][u].lastLossFactor <= marketState[id].lossFactor
# noCreditAndDebt
@custom:invariant forall bytes32 id, address u :: position[id][u].credit == 0 || position[id][u].debt == 0
# enabledLltvIsLessThanOrEqualToOne
@custom:invariant forall uint256 l :: isLltvEnabled[l] ==> l <= WAD
# Certora's rule precondition lastAccrual <= block.timestamp (OnlyAuthorizedCanChangeUpdatedValues)
@custom:invariant forall bytes32 id, address u :: position[id][u].lastAccrual <= __time
# marketLossFactorMonotonicallyIncreases: lossFactor mirror (synced in liquidate)
@custom:invariant forall bytes32 id :: marketState[id].lossFactor == aLf[id]

# takeInputOutputConsistency (first assertion; the second is at take's sync, AuthFrames.spec)
== function Midnight.take
@custom:ensures old(units) == 0 ==> __ret0 == 0 && __ret1 == 0

# liquidateInputOutputConsistency
== function Midnight.liquidate
@custom:ensures old(seizedAssets) == 0 || old(repaidUnits) == 0
@custom:ensures old(seizedAssets) == 0 || __ret0 == old(seizedAssets)
@custom:ensures old(repaidUnits) == 0 || __ret1 == old(repaidUnits)
@custom:ensures old(repaidUnits) == 0 && old(seizedAssets) == 0 ==> __ret0 == 0 && __ret1 == 0
