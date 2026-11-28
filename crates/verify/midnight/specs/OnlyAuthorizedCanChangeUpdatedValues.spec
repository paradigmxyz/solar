# OnlyAuthorizedCanChangeUpdatedValues.spec: outside liquidate, only an authorized caller (or the
# maker's ratifier, in take) changes the credit and pending fee that updatePositionView returns.
#
# The updated values are a function of the position's credit, pendingFee, lastLossFactor and
# lastAccrual, the market's lossFactor, block.timestamp and the market (its maturity). The proof
# has two parts:
# - every write to those four position fields is followed by a mirror sync (contract invariants
#   below) at an annotated point: take and withdraw assert OA_TAKE / OA_AUTH at their syncs and at
#   their _updatePosition calls; _updatePosition's own sync is reached otherwise only from
#   updatePosition; lossFactor changes only in liquidate (Midnight.spec, mirror aLf);
# - AuthHarness.authUpdateKeepsView proves that _updatePosition leaves updatePositionView's
#   credit and pending fee unchanged (the case Certora's rule covers for updatePosition).
# Certora's requires (pendingFee <= credit, lastLossFactor <= lossFactor, lastAccrual <=
# block.timestamp) are contract invariants here (Midnight.spec), proved, not assumed.

== contract Midnight
@custom:ghost mapping(bytes32 => mapping(address => uint128)) aPending
@custom:ghost mapping(bytes32 => mapping(address => uint128)) aLastLf
@custom:ghost mapping(bytes32 => mapping(address => uint128)) aLastAcc
@custom:invariant forall bytes32 id, address u :: position[id][u].pendingFee == aPending[id][u]
@custom:invariant forall bytes32 id, address u :: position[id][u].lastLossFactor == aLastLf[id][u]
@custom:invariant forall bytes32 id, address u :: position[id][u].lastAccrual == aLastAcc[id][u]
