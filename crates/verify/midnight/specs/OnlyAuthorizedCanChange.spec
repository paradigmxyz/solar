# OnlyAuthorizedCanChange.spec (certora/specs/OnlyAuthorizedCanChange.spec): only a user or an
# account the user authorized (or the maker's ratifier, in take) changes the user's credit, debt,
# collateral, consumed amounts and authorizations.
#
# Certora checks each entry point's body with callbacks and tokens unable to reenter. Here every
# variable has a ghost mirror (contract invariant variable == mirror), and the mirror is synced
# only at annotated points (AuthFrames.spec), each asserting OA_AUTH or OA_TAKE of the user whose
# entry it syncs. Every write is followed by a sync before the next exit or external call, so the
# rule holds for each frame at any reentrancy depth, multicall included. liquidate and
# updatePosition (and, for consumed, take) sync without an assertion, as Certora excludes them.

@define OA_AUTH(u) (u == msg.sender || isAuthorized[u][msg.sender])
# In take, the maker consents through its ratifier: the maker authorized offer.ratifier and the
# ratifier's isRatified returned CALLBACK_SUCCESS (the require before every write).
@define OA_TAKE(u) (OA_AUTH(u) || (u == offer.maker && isAuthorized[offer.maker][offer.ratifier]))

== contract Midnight
@custom:ghost mapping(bytes32 => mapping(address => uint128)) aCredit
@custom:ghost mapping(bytes32 => mapping(address => uint128)) aDebt
@custom:ghost mapping(bytes32 => mapping(address => mapping(uint256 => uint128))) aColl
@custom:ghost mapping(address => mapping(bytes32 => uint128)) aConsumed
@custom:ghost mapping(address => mapping(address => bool)) aAuth
# onlyAuthorizedCanChangeCreditAndDebtExceptLiquidateAndUpdatePosition
@custom:invariant forall bytes32 id, address u :: position[id][u].credit == aCredit[id][u]
@custom:invariant forall bytes32 id, address u :: position[id][u].debt == aDebt[id][u]
# onlyAuthorizedCanChangeCollateralExceptLiquidate
@custom:invariant forall bytes32 id, address u, uint256 i :: i < 128 ==> position[id][u].collateral[i] == aColl[id][u][i]
# onlyAuthorizedCanChangeConsumedExceptTake
@custom:invariant forall address u, bytes32 g :: consumed[u][g] == aConsumed[u][g]
# onlyAuthorizedCanChangeIsAuthorized
@custom:invariant forall address a, address b :: isAuthorized[a][b] == aAuth[a][b]

# unauthorizedTakeFails
== function Midnight.take
@custom:ensures taker == msg.sender || old(isAuthorized[taker][msg.sender])

# setIsAuthorizedIsolation
== function Midnight.setIsAuthorized
@custom:ensures forall address o, address a :: (o != onBehalf || a != authorized) ==> isAuthorized[o][a] == old(isAuthorized[o][a])
@custom:ensures isAuthorized[onBehalf][authorized] == newIsAuthorized
