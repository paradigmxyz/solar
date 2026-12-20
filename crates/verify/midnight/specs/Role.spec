# Role.spec (certora/specs/Role.spec): who may change Midnight's roles, LLTV tiers, liquidation
# cursors, fees and tick spacings, and the liveness of each setter.
#
# "Only X can change V" rules are parametric over every entry point in Certora (multicall
# removed). Here each such V has a ghost mirror and the contract invariant V == mirror: the
# mirror changes only at annotated points (AuthFrames.spec), each with an @custom:assert saying
# who writes and when. As invariants are checked at every exit and before every external call,
# no write to V can escape an annotated point, in any function, at any reentrancy depth,
# multicall included. Mirrors of flags (LLTV tiers, cursors) are only ever set to true, so the
# flags only grow.
#
# Liveness rules (!lastReverted <=> cond) are @custom:succeeds-if cond (<=) plus ensures cond
# (=>, with old() for the pre-state). msg.value == 0 is part of every non-payable entry point
# (solar-verify assumes it, as the dispatcher reverts otherwise).

@define ROLE_FEE_OF(id, index) (index == 0 ? marketState[id].settlementFeeCbp0 : index == 1 ? marketState[id].settlementFeeCbp1 : index == 2 ? marketState[id].settlementFeeCbp2 : index == 3 ? marketState[id].settlementFeeCbp3 : index == 4 ? marketState[id].settlementFeeCbp4 : index == 5 ? marketState[id].settlementFeeCbp5 : marketState[id].settlementFeeCbp6)
# maxSettlementFee(index) of ConstantsLib, written out (index <= 6).
@define ROLE_MAX_SF(index) (index == 0 ? MAX_SETTLEMENT_FEE_0_DAYS : index == 1 ? MAX_SETTLEMENT_FEE_1_DAY : index == 2 ? MAX_SETTLEMENT_FEE_7_DAYS : index == 3 ? MAX_SETTLEMENT_FEE_30_DAYS : index == 4 ? MAX_SETTLEMENT_FEE_90_DAYS : index == 5 ? MAX_SETTLEMENT_FEE_180_DAYS : MAX_SETTLEMENT_FEE_360_DAYS)

== contract Midnight
@custom:ghost address roleCfg
@custom:ghost address roleFeeSetter
@custom:ghost address roleFeeClaimer
@custom:ghost address roleTss
@custom:ghost mapping(uint256 => bool) roleLltv
@custom:ghost mapping(uint256 => bool) roleCursor
@custom:ghost mapping(bytes32 => uint32) roleCf
@custom:ghost mapping(address => uint32) roleDefCf
@custom:ghost mapping(bytes32 => uint8) roleTs
# onlyConfiguratorCanChange{Configurator,FeeSetter,FeeClaimer,TickSpacingSetter}
@custom:invariant configurator == roleCfg
@custom:invariant feeSetter == roleFeeSetter
@custom:invariant feeClaimer == roleFeeClaimer
@custom:invariant tickSpacingSetter == roleTss
# onlyConfiguratorCanEnableLltv, onlyConfiguratorCanEnableLiquidationCursor, liquidationCursorsOnlyGrow
@custom:invariant forall uint256 l :: isLltvEnabled[l] == roleLltv[l]
@custom:invariant forall uint256 c :: isLiquidationCursorEnabled[c] == roleCursor[c]
# onlyFeeSetterCanChangeMarketContinuousFeePostCreation, onlyFeeSetterCanChangeDefaultContinuousFee
@custom:invariant forall bytes32 id :: marketState[id].continuousFee == roleCf[id]
@custom:invariant forall address t :: defaultContinuousFee[t] == roleDefCf[t]
# onlyTickSpacingSetterCanChangeMarketTickSpacingPostCreation (also CreatedMarkets)
@custom:invariant forall bytes32 id :: marketState[id].tickSpacing == roleTs[id]
# liquidationCursorsBelowOne (= Midnight.spec enabledLiquidationCursorsIsLessThanOne)
@custom:invariant forall uint256 c :: isLiquidationCursorEnabled[c] ==> c < WAD

# ---------------------------------------------------------------- configurator liveness

== function Midnight.setConfigurator
@custom:succeeds-if msg.sender == configurator
@custom:ensures msg.sender == old(configurator)
@custom:ensures configurator == newConfigurator

== function Midnight.setFeeSetter
@custom:succeeds-if msg.sender == configurator
@custom:ensures msg.sender == old(configurator)
@custom:ensures feeSetter == newFeeSetter

== function Midnight.setFeeClaimer
@custom:succeeds-if msg.sender == configurator
@custom:ensures msg.sender == old(configurator)
@custom:ensures feeClaimer == newFeeClaimer

== function Midnight.setTickSpacingSetter
@custom:succeeds-if msg.sender == configurator
@custom:ensures msg.sender == old(configurator)
@custom:ensures tickSpacingSetter == newTickSpacingSetter

== function Midnight.enableLltv
@custom:succeeds-if msg.sender == configurator && lltv <= WAD
@custom:ensures msg.sender == old(configurator) && lltv <= WAD
@custom:ensures isLltvEnabled[lltv]

== function Midnight.enableLiquidationCursor
@custom:succeeds-if msg.sender == configurator && liquidationCursor < WAD
@custom:ensures msg.sender == old(configurator) && liquidationCursor < WAD
@custom:ensures isLiquidationCursorEnabled[liquidationCursor]

# ---------------------------------------------------------------- fee setter liveness

== function Midnight.setMarketSettlementFee
@custom:succeeds-if msg.sender == feeSetter && index <= 6 && newSettlementFee <= ROLE_MAX_SF(index) && newSettlementFee % CBP == 0 && marketState[id].tickSpacing > 0
@custom:ensures msg.sender == old(feeSetter) && index <= 6 && newSettlementFee <= ROLE_MAX_SF(index) && newSettlementFee % CBP == 0 && old(marketState[id].tickSpacing) > 0
@custom:ensures ROLE_FEE_OF(id, index) * CBP == newSettlementFee

== function Midnight.setDefaultSettlementFee
@custom:succeeds-if msg.sender == feeSetter && index <= 6 && newSettlementFee <= ROLE_MAX_SF(index) && newSettlementFee % CBP == 0
@custom:ensures msg.sender == old(feeSetter) && index <= 6 && newSettlementFee <= ROLE_MAX_SF(index) && newSettlementFee % CBP == 0
@custom:ensures defaultSettlementFeeCbp[loanToken][index] * CBP == newSettlementFee

== function Midnight.setMarketContinuousFee
@custom:succeeds-if msg.sender == feeSetter && newContinuousFee <= MAX_CONTINUOUS_FEE && marketState[id].tickSpacing > 0
@custom:ensures msg.sender == old(feeSetter) && newContinuousFee <= MAX_CONTINUOUS_FEE && old(marketState[id].tickSpacing) > 0
@custom:ensures marketState[id].continuousFee == newContinuousFee

== function Midnight.setDefaultContinuousFee
@custom:succeeds-if msg.sender == feeSetter && newContinuousFee <= MAX_CONTINUOUS_FEE
@custom:ensures msg.sender == old(feeSetter) && newContinuousFee <= MAX_CONTINUOUS_FEE
@custom:ensures defaultContinuousFee[loanToken] == newContinuousFee

# ---------------------------------------------------------------- tick spacing setter liveness

== function Midnight.setMarketTickSpacing
@custom:succeeds-if msg.sender == tickSpacingSetter && marketState[id].tickSpacing > 0 && newTickSpacing > 0 && marketState[id].tickSpacing % newTickSpacing == 0
@custom:ensures msg.sender == old(tickSpacingSetter) && old(marketState[id].tickSpacing) > 0 && newTickSpacing > 0 && old(marketState[id].tickSpacing) % newTickSpacing == 0
@custom:ensures marketState[id].tickSpacing == newTickSpacing

# ---------------------------------------------------------------- fee claimer
# The token transfer at the end may reenter (Certora assumes tokens do not): the caller check is
# on the pre-state, and the effects are asserted at the transfer (AuthFrames.spec).

== function Midnight.claimSettlementFee
@custom:ensures msg.sender == old(feeClaimer)
@custom:ensures amount <= old(claimableSettlementFee[token])

== function Midnight.claimContinuousFee
@custom:ensures msg.sender == old(feeClaimer)
