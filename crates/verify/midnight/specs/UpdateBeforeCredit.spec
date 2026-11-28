# ======================================================================== acct: UpdateBeforeCredit
# certora/specs/UpdateBeforeCredit.spec. acctEpoch is bumped when take or withdraw starts its own
# accounting (after touchMarket); _updatePosition stamps acctUpd[id][user] with it. At every
# load or store of credit in take and withdraw (the only functions besides _updatePosition,
# hasCredit, updatePositionView and the getters that access credit), the position was updated
# in this frame, or the load reads 0 / the store does not change the value (Certora's hooks
# ignore exactly these). Stores elsewhere are excluded by the acctCredit mirror (Acct.spec).

== contract Midnight
@custom:ghost uint256 acctEpoch
@custom:ghost mapping(bytes32 => mapping(address => uint256)) acctUpd

== statement Midnight.take /MarketState storage _marketState = marketState\[id\];/
@custom:ghost acctEpoch = acctEpoch + 1

== statement Midnight.withdraw /MarketState storage _marketState = marketState\[id\];/
@custom:ghost acctEpoch = acctEpoch + 1

== statement Midnight._updatePosition /emit EventsLib.UpdatePosition/
@custom:ghost acctUpd[id][user] = acctEpoch

== statement Midnight.take /uint256 sellerCreditDecrease = UtilsLib.min\(units, sellerPos.credit\);/
@custom:assert acctUpd[id][seller] == acctEpoch || position[id][seller].credit == 0

== statement Midnight.take /uint128 sellerPendingFeeDecrease = sellerPos.credit > 0/
@custom:assert acctUpd[id][seller] == acctEpoch || position[id][seller].credit == 0

== statement Midnight.take /buyerPos.credit \+= /
@custom:assert acctUpd[id][buyer] == acctEpoch || (position[id][buyer].credit == 0 && buyerCreditIncrease == 0)

== statement Midnight.take /sellerPos.credit -= /
@custom:assert acctUpd[id][seller] == acctEpoch || (position[id][seller].credit == 0 && sellerCreditDecrease == 0)

== statement Midnight.withdraw /if \(_position.credit > 0\) \{/
@custom:assert acctUpd[id][onBehalf] == acctEpoch

== statement Midnight.withdraw /_position.credit -= /
@custom:assert acctUpd[id][onBehalf] == acctEpoch
