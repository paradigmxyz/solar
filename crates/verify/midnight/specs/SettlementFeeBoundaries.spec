# SettlementFeeBoundaries.spec (certora/specs/SettlementFeeBoundaries.spec): settlement fees stay
# below their per-index caps, a new market copies its loan token's default fees, only the fee
# setter changes them (mirrors synced in AuthFrames.spec), and settlementFee interpolates between
# breakpoints (ensures of AuthHarness.authSettlementFee).

== contract Midnight
@custom:ghost mapping(bytes32 => mapping(uint256 => uint16)) sfMk
@custom:ghost mapping(address => mapping(uint256 => uint16)) sfDef
# onlyFeeSetterCanChangeMarketSettlementFeesPostCreation
@custom:invariant forall bytes32 id :: marketState[id].settlementFeeCbp0 == sfMk[id][0] && marketState[id].settlementFeeCbp1 == sfMk[id][1] && marketState[id].settlementFeeCbp2 == sfMk[id][2] && marketState[id].settlementFeeCbp3 == sfMk[id][3] && marketState[id].settlementFeeCbp4 == sfMk[id][4] && marketState[id].settlementFeeCbp5 == sfMk[id][5] && marketState[id].settlementFeeCbp6 == sfMk[id][6]
# onlyFeeSetterCanChangeDefaultSettlementFees
@custom:invariant forall address t, uint256 i :: i < 7 ==> defaultSettlementFeeCbp[t][i] == sfDef[t][i]
# defaultSettlementFeePerIndexBound
@custom:invariant forall address t, uint256 i :: i <= 6 ==> defaultSettlementFeeCbp[t][i] * CBP <= ROLE_MAX_SF(i)
# marketSettlementFeePerIndexBound
@custom:invariant forall bytes32 id :: marketState[id].settlementFeeCbp0 * CBP <= MAX_SETTLEMENT_FEE_0_DAYS && marketState[id].settlementFeeCbp1 * CBP <= MAX_SETTLEMENT_FEE_1_DAY && marketState[id].settlementFeeCbp2 * CBP <= MAX_SETTLEMENT_FEE_7_DAYS && marketState[id].settlementFeeCbp3 * CBP <= MAX_SETTLEMENT_FEE_30_DAYS && marketState[id].settlementFeeCbp4 * CBP <= MAX_SETTLEMENT_FEE_90_DAYS && marketState[id].settlementFeeCbp5 * CBP <= MAX_SETTLEMENT_FEE_180_DAYS && marketState[id].settlementFeeCbp6 * CBP <= MAX_SETTLEMENT_FEE_360_DAYS
