# ======================================================================== acct: NetCredit
# certora/specs/NetCredit.spec. Net credit = up-to-date credit - up-to-date pending fee
# (ACCT_VC - ACCT_VP = slashed credit - slashed pending fee: the accrued fee cancels).
@define ACCT_NET(m, id, u) (ACCT_VC(m, id, u) - ACCT_VP(m, id, u))
@define ACCT_NC_PRE(id, u) (position[id][u].pendingFee <= position[id][u].credit && position[id][u].lastLossFactor <= marketState[id].lossFactor && position[id][u].lastAccrual <= block.timestamp)

# pendingFeeZeroAfterMaturity, inductive step at every write of pendingFee/lastAccrual (the
# function's own market: the only market with that id): take, withdraw here, _updatePosition in
# harness/AcctHarness.sol (acctUpdatePosition), which also proves netCreditUnaffected's step.
== statement Midnight.take /address buyerCallback = /
@custom:assert (aLastAcc[id][buyer] < offer.market.maturity || aPending[id][buyer] == 0) ==> (position[id][buyer].lastAccrual < offer.market.maturity || position[id][buyer].pendingFee == 0)
@custom:assert (aLastAcc[id][seller] < offer.market.maturity || aPending[id][seller] == 0) ==> (position[id][seller].lastAccrual < offer.market.maturity || position[id][seller].pendingFee == 0)
# takeNetCreditChangeForBuyerAndSeller (the buyer side rests on continuousFee * timeToMaturity
# <= WAD: Midnight.spec's continuousFeeBounded and maturityBoundedById).
@custom:assert position[id][buyer].credit - position[id][buyer].pendingFee >= acctSnapBVC - acctSnapBVP
@custom:assert position[id][seller].credit - position[id][seller].pendingFee <= acctSnapSVC - acctSnapSVP

== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert (aLastAcc[id][onBehalf] < market.maturity || aPending[id][onBehalf] == 0) ==> (position[id][onBehalf].lastAccrual < market.maturity || position[id][onBehalf].pendingFee == 0)
# withdrawNetCreditNonIncreasing.
@custom:assert position[id][onBehalf].credit - position[id][onBehalf].pendingFee <= acctSnapVC - acctSnapVP
# withdrawDoesNotChangeOtherNetCredit: no other position's view input changes.
@custom:assert forall bytes32 i, address u :: (i != id || u != onBehalf) ==> position[i][u].credit == aCredit[i][u] && position[i][u].pendingFee == aPending[i][u] && position[i][u].lastLossFactor == aLastLf[i][u] && position[i][u].lastAccrual == aLastAcc[i][u]
@custom:assert forall bytes32 i :: marketState[i].lossFactor == aLf[i]

# liquidateWithoutBadDebtDoesNotChangeCredit: liquidate writes no position's view inputs.
== statement Midnight.liquidate /address payer = callback/
@custom:assert forall bytes32 i, address u :: position[i][u].credit == aCredit[i][u] && position[i][u].pendingFee == aPending[i][u] && position[i][u].lastLossFactor == aLastLf[i][u] && position[i][u].lastAccrual == aLastAcc[i][u]
@custom:assert forall bytes32 i :: i != id ==> marketState[i].lossFactor == aLf[i]

# liquidateNetCreditNonIncreasing: liquidate changes no position's view inputs but may raise this
# market's lossFactor (aLf holds it before); every user's net credit (slashed credit - slashed
# pending fee, the accrued fee cancels) does not grow. Rests on mulDivDown monotone in b and
# mulDivUp Lipschitz in b (MulDivLemmas.axiomMathMulDivDownMonotoneB, axiomMathMulDivUpLipschitzB),
# combined in AcctLemmas.netFMono.
@define ACCT_NETF(c, p, llf, lf) (ACCT_PSC(c, llf, lf) - ACCT_PSPF(c, p, ACCT_PSC(c, llf, lf)))
== statement Midnight.liquidate /address payer = callback/
# For an arbitrary user (acctAnyUser, a ghost nothing writes, so it holds any value: the assert is
# the assert for every user), over AcctLemmas.netF (an opaque unbounded spec function whose body is
# ACCT_NETF) and the mirrors, which equal every position's view inputs here (asserted just above):
# net credit at the new loss factor <= net credit at the old one, by AcctLemmas.netFMono (proved).
# Not a forall: solar-verify applies no lemma under a quantified goal's own binder (GAPS).
@custom:assert marketState[id].lossFactor >= aLf[id]
@custom:assert aLastLf[id][acctAnyUser] <= aLf[id]
@custom:assert aPending[id][acctAnyUser] <= aCredit[id][acctAnyUser]
@custom:use AcctLemmas.netFMono(aCredit[id][acctAnyUser], aPending[id][acctAnyUser], aLastLf[id][acctAnyUser], aLf[id], marketState[id].lossFactor)
@custom:assert AcctLemmas.netF(aCredit[id][acctAnyUser], aPending[id][acctAnyUser], aLastLf[id][acctAnyUser], marketState[id].lossFactor) <= AcctLemmas.netF(aCredit[id][acctAnyUser], aPending[id][acctAnyUser], aLastLf[id][acctAnyUser], aLf[id])
