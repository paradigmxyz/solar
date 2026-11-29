# ======================================================================== acct: ContinuousFee
# certora/specs/ContinuousFee.spec, against the view snapshots of Acct.spec (taken before the
# function's own _updatePosition calls) at the end of its own writes.
@define ACCT_TTM(m) (m.maturity > block.timestamp ? m.maturity - block.timestamp : 0)

# continuousFeeNotOverchargedForBuyer, pendingFeeDecreasesProportionallyForSeller,
# continuousFeeCreditIncreasesByAccruedFees, takeDoesNotAffectThirdParties.
== statement Midnight.take /address buyerCallback = /
@custom:assert position[id][buyer].pendingFee == acctSnapBVP + ((position[id][buyer].credit - acctSnapBVC) * marketState[id].continuousFee * ACCT_TTM(offer.market)) / 1000000000000000000
@custom:assert acctSnapSVC == 0 ? position[id][seller].pendingFee == acctSnapSVP : acctSnapSVP == position[id][seller].pendingFee + (acctSnapSVP * (acctSnapSVC - position[id][seller].credit) + acctSnapSVC - 1) / acctSnapSVC
@custom:assert marketState[id].continuousFeeCredit == acctSnapCFC + acctSnapBVF + acctSnapSVF
@custom:assert forall address u :: u != buyer && u != seller ==> position[id][u].credit == aCredit[id][u] && position[id][u].pendingFee == aPending[id][u] && position[id][u].lastLossFactor == aLastLf[id][u] && position[id][u].lastAccrual == aLastAcc[id][u]
@custom:assert marketState[id].lossFactor == aLf[id]

# pendingFeeDecreasesProportionallyOnWithdraw. Steps: right after the update the position is the
# snapshot view (pending fee <= credit); the decrease is mulDivUp(pending, units, credit), whose
# definition and bound (<= units, as pending <= credit) are MulDivLemmas' (proved).
== statement Midnight.withdraw /Position storage _position = position\[id\]\[onBehalf\];/
@custom:assert position[id][onBehalf].credit == acctSnapVC
@custom:assert position[id][onBehalf].pendingFee == acctSnapVP
@custom:assert acctSnapVP <= acctSnapVC

== statement Midnight.withdraw /_position.pendingFee -= pendingFeeDecrease;/
@custom:use MulDivLemmas.mulDivUpDef(position[id][onBehalf].pendingFee, units, position[id][onBehalf].credit)
@custom:use MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorA(position[id][onBehalf].pendingFee, units, position[id][onBehalf].credit)

== statement Midnight.withdraw /emit EventsLib.Withdraw/
== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert acctSnapVC == 0 ? position[id][onBehalf].pendingFee == acctSnapVP : position[id][onBehalf].pendingFee == acctSnapVP - (acctSnapVP * units + acctSnapVC - 1) / acctSnapVC
