# ======================================================================== acct (shared)
# Shared mirrors for the accounting and fee area (BalanceEffects, WithdrawableMonotonicity,
# Consume, PostMaturityDebt, PostMaturityWithdrawable, LossFactor, ...).
#
# Certora proves "f leaves X unchanged" / "f never decreases X" parametrically and assumes
# callbacks do not reenter. Here each mirrored storage field X has a ghost copy acctX and a
# contract invariant X == acctX. The mirror is synced (copied from storage) right after each
# write site, before the next external call, and the per-write property (direction of change,
# who may change it) is asserted against the mirror's old value at that point. Since the
# invariant is assumed on entry and checked at every exit and before every external call of
# every function (multicall kept), no write escapes a sync: the properties hold per frame at
# any reentrancy depth.

@define ACCT_MAX128 340282366920938463463374607431768211455

== contract Midnight
@custom:ghost mapping(bytes32 => uint256) acctW
@custom:ghost mapping(bytes32 => uint256) acctTU
@custom:ghost mapping(bytes32 => uint256) acctLF
@custom:ghost mapping(address => uint256) acctCSF
@custom:ghost mapping(address => mapping(bytes32 => uint256)) acctConsumed
@custom:ghost mapping(bytes32 => mapping(address => uint256)) acctCredit
@custom:ghost mapping(bytes32 => mapping(address => uint256)) acctDebt
@custom:ghost mapping(bytes32 => mapping(address => mapping(uint256 => uint256))) acctColl
@custom:invariant forall bytes32 i :: marketState[i].withdrawable == acctW[i]
@custom:invariant forall bytes32 i :: marketState[i].totalUnits == acctTU[i]
@custom:invariant forall bytes32 i :: marketState[i].lossFactor == acctLF[i]
@custom:invariant forall address t :: claimableSettlementFee[t] == acctCSF[t]
@custom:invariant forall address u, bytes32 g :: consumed[u][g] == acctConsumed[u][g]
@custom:invariant forall bytes32 i, address u :: position[i][u].credit == acctCredit[i][u]
@custom:invariant forall bytes32 i, address u :: position[i][u].debt == acctDebt[i][u]
@custom:invariant forall bytes32 i, address u, uint256 k :: k < 128 ==> position[i][u].collateral[k] == acctColl[i][u][k]

# ---------------------------------------------------------------- write sites

# claimSettlementFee: claimable decreases by exactly amount.
== statement Midnight.claimSettlementFee /emit EventsLib.ClaimSettlementFee/
@custom:assert claimableSettlementFee[token] == acctCSF[token] - amount
@custom:ghost acctCSF[token] = claimableSettlementFee[token]

# claimContinuousFee: totalUnits and withdrawable decrease by exactly amount.
== statement Midnight.claimContinuousFee /emit EventsLib.ClaimContinuousFee/
@custom:assert marketState[id].withdrawable == acctW[id] - amount
@custom:assert marketState[id].totalUnits == acctTU[id] - amount
@custom:ghost acctW[id] = marketState[id].withdrawable
@custom:ghost acctTU[id] = marketState[id].totalUnits

# take: every write (including the _updatePosition calls) happens before this line, and
# every external call before it is a view call.
== statement Midnight.take /address buyerCallback = /
@custom:assert consumed[offer.maker][offer.group] >= acctConsumed[offer.maker][offer.group]
@custom:assert block.timestamp > offer.market.maturity ==> position[id][seller].debt <= acctDebt[id][seller]
@custom:assert position[id][buyer].debt <= acctDebt[id][buyer]
@custom:assert block.timestamp > offer.market.maturity ==> marketState[id].totalUnits <= acctTU[id]
@custom:assert claimableSettlementFee[offer.market.loanToken] >= acctCSF[offer.market.loanToken]
@custom:ghost acctConsumed[offer.maker][offer.group] = consumed[offer.maker][offer.group]
@custom:ghost acctDebt[id][buyer] = position[id][buyer].debt
@custom:ghost acctDebt[id][seller] = position[id][seller].debt
@custom:ghost acctCredit[id][buyer] = position[id][buyer].credit
@custom:ghost acctCredit[id][seller] = position[id][seller].credit
@custom:ghost acctTU[id] = marketState[id].totalUnits
@custom:ghost acctCSF[offer.market.loanToken] = claimableSettlementFee[offer.market.loanToken]

# withdraw: credit, withdrawable and totalUnits decrease.
== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:assert marketState[id].withdrawable == acctW[id] - units
@custom:assert marketState[id].totalUnits == acctTU[id] - units
@custom:ghost acctW[id] = marketState[id].withdrawable
@custom:ghost acctTU[id] = marketState[id].totalUnits
@custom:ghost acctCredit[id][onBehalf] = position[id][onBehalf].credit

# repay: debt decreases and withdrawable increases by units.
== statement Midnight.repay /address payer = callback/
@custom:assert position[id][onBehalf].debt == acctDebt[id][onBehalf] - units
@custom:assert marketState[id].withdrawable == acctW[id] + units
@custom:ghost acctDebt[id][onBehalf] = position[id][onBehalf].debt
@custom:ghost acctW[id] = marketState[id].withdrawable

# _updatePosition (inlined into updatePosition, take and withdraw).
== statement Midnight._updatePosition /emit EventsLib.UpdatePosition/
@custom:ghost acctCredit[id][user] = position[id][user].credit

# setConsumed: consumed never decreases.
== statement Midnight.setConsumed /emit EventsLib.SetConsumed/
@custom:assert consumed[onBehalf][group] >= acctConsumed[onBehalf][group]
@custom:ghost acctConsumed[onBehalf][group] = consumed[onBehalf][group]

# supplyCollateral: collateral of (id, onBehalf, collateralIndex) increases by assets.
== statement Midnight.supplyCollateral /emit EventsLib.SupplyCollateral/
@custom:assert position[id][onBehalf].collateral[collateralIndex] == acctColl[id][onBehalf][collateralIndex] + assets
@custom:ghost acctColl[id][onBehalf][collateralIndex] = position[id][onBehalf].collateral[collateralIndex]

# withdrawCollateral: synced before isHealthy's oracle calls.
== statement Midnight.withdrawCollateral /if \(newCollateral == 0 && assets > 0\)/
@custom:assert position[id][onBehalf].collateral[collateralIndex] == acctColl[id][onBehalf][collateralIndex] - assets
@custom:ghost acctColl[id][onBehalf][collateralIndex] = position[id][onBehalf].collateral[collateralIndex]

# liquidate: debt and totalUnits only decrease, withdrawable only increases, and only the
# liquidated collateral entry changes.
== statement Midnight.liquidate /address payer = callback/
@custom:assert position[id][borrower].debt <= acctDebt[id][borrower]
@custom:assert marketState[id].totalUnits <= acctTU[id]
@custom:assert marketState[id].withdrawable == acctW[id] + repaidUnits
@custom:assert position[id][borrower].collateral[collateralIndex] == acctColl[id][borrower][collateralIndex] - seizedAssets
@custom:ghost acctDebt[id][borrower] = position[id][borrower].debt
@custom:ghost acctTU[id] = marketState[id].totalUnits
@custom:ghost acctW[id] = marketState[id].withdrawable
@custom:ghost acctLF[id] = marketState[id].lossFactor
@custom:ghost acctColl[id][borrower][collateralIndex] = position[id][borrower].collateral[collateralIndex]

# ---------------------------------------------------------------- up-to-date position view
# updatePositionView's arithmetic as spec expressions over storage: post-slash credit, post-slash
# pending fee, accrued fee, and the returned credit (VC) and pending fee (VP).
@define ACCT_PSC(c, llf, lf) (llf < ACCT_MAX128 ? UtilsLib.mulDivDown(c, ACCT_MAX128 - lf, ACCT_MAX128 - llf) : 0)
@define ACCT_PSPF(c, p, psc) (c > 0 ? p - UtilsLib.mulDivUp(p, c - psc, c) : 0)
@define ACCT_FEE(pspf, la, mat) (la < mat ? UtilsLib.mulDivDown(pspf, (block.timestamp < mat ? block.timestamp : mat) - la, mat - la) : 0)
@define ACCT_P_PSC(id, u) ACCT_PSC(position[id][u].credit, position[id][u].lastLossFactor, marketState[id].lossFactor)
@define ACCT_P_PSPF(id, u) ACCT_PSPF(position[id][u].credit, position[id][u].pendingFee, ACCT_P_PSC(id, u))
@define ACCT_VF(m, id, u) ACCT_FEE(ACCT_P_PSPF(id, u), position[id][u].lastAccrual, m.maturity)
@define ACCT_VC(m, id, u) (ACCT_P_PSC(id, u) - ACCT_VF(m, id, u))
@define ACCT_VP(m, id, u) (ACCT_P_PSPF(id, u) - ACCT_VF(m, id, u))

# Snapshots of the up-to-date view, taken right before the function's own _updatePosition
# calls (after touchMarket): what Certora reads with updatePositionView before the call.
== contract Midnight
@custom:ghost uint256 acctSnapVC
@custom:ghost uint256 acctSnapVP
@custom:ghost uint256 acctSnapVF
@custom:ghost uint256 acctSnapCFC
@custom:ghost uint256 acctSnapBVC
@custom:ghost uint256 acctSnapBVP
@custom:ghost uint256 acctSnapBVF
@custom:ghost uint256 acctSnapSVC
@custom:ghost uint256 acctSnapSVP
@custom:ghost uint256 acctSnapSVF

== statement Midnight.withdraw /_updatePosition\(market, id, onBehalf\);/
@custom:ghost acctSnapVC = ACCT_VC(market, id, onBehalf)
@custom:ghost acctSnapVP = ACCT_VP(market, id, onBehalf)
@custom:ghost acctSnapVF = ACCT_VF(market, id, onBehalf)
@custom:ghost acctSnapCFC = marketState[id].continuousFeeCredit

== statement Midnight.take /if \(hasCredit\(id, buyer\) \|\| units > buyerPos.debt\)/
@custom:ghost acctSnapBVC = ACCT_VC(offer.market, id, buyer)
@custom:ghost acctSnapBVP = ACCT_VP(offer.market, id, buyer)
@custom:ghost acctSnapBVF = ACCT_VF(offer.market, id, buyer)
@custom:ghost acctSnapSVC = ACCT_VC(offer.market, id, seller)
@custom:ghost acctSnapSVP = ACCT_VP(offer.market, id, seller)
@custom:ghost acctSnapSVF = ACCT_VF(offer.market, id, seller)
@custom:ghost acctSnapCFC = marketState[id].continuousFeeCredit


# ---------------------------------------------------------------- position fee/loss mirrors
== contract Midnight
@custom:ghost mapping(bytes32 => mapping(address => uint256)) acctPF
@custom:ghost mapping(bytes32 => mapping(address => uint256)) acctLLF
@custom:ghost mapping(bytes32 => mapping(address => uint256)) acctLA
@custom:invariant forall bytes32 i, address u :: position[i][u].pendingFee == acctPF[i][u]
@custom:invariant forall bytes32 i, address u :: position[i][u].lastLossFactor == acctLLF[i][u]
@custom:invariant forall bytes32 i, address u :: position[i][u].lastAccrual == acctLA[i][u]

== statement Midnight._updatePosition /emit EventsLib.UpdatePosition/
@custom:ghost acctPF[id][user] = position[id][user].pendingFee
@custom:ghost acctLLF[id][user] = position[id][user].lastLossFactor
@custom:ghost acctLA[id][user] = position[id][user].lastAccrual

== statement Midnight.take /address buyerCallback = /
@custom:ghost acctPF[id][buyer] = position[id][buyer].pendingFee
@custom:ghost acctPF[id][seller] = position[id][seller].pendingFee

== statement Midnight.withdraw /emit EventsLib.Withdraw/
@custom:ghost acctPF[id][onBehalf] = position[id][onBehalf].pendingFee

