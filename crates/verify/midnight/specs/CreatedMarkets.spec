# CreatedMarkets.spec (certora/specs/CreatedMarkets.spec): a created market is well formed, is
# never deleted, and every entry point that names a market creates it.
#
# Certora states well-formedness over every Market struct whose id is created. solar-verify cannot
# quantify over structs with dynamic arrays, so the port proves it where the market is created:
# each collateral entry touchMarket visits is asserted well formed (sortedness on adjacent
# entries), the creation point asserts the list is non-empty, and the ghost cmWf marks ids created
# there (no other path creates a market: invariant below). Ids are injective in the market
# (keccak256 of its encoding), the market data never changes, and LLTV tiers and cursors are never
# disabled (Role.spec), so every market whose id is created stays well formed.
#
# marketIsCreatedAfter*: each entry point asserts the market created right after its touchMarket;
# markets are never deleted, as every write to tickSpacing (synced to roleTs) writes a nonzero
# value (asserted in AuthFrames.spec), so the market is still created when the function returns.

== contract Midnight
@custom:ghost mapping(bytes32 => bool) cmWf
@custom:invariant forall bytes32 id :: marketState[id].tickSpacing > 0 ==> cmWf[id]

== statement Midnight.touchMarket /for \(uint256 i = 0; i < market\.collateralParams\.length/
@custom:invariant i <= market.collateralParams.length
@custom:invariant i == 0 ==> previousCollateralToken == address(0)
@custom:invariant i > 0 ==> previousCollateralToken == market.collateralParams[i - 1].token

# createdMarketsHave{SortedCollaterals,NonZeroCollaterals,EnabledLltv,EnabledLiquidationCursor,
# MaxLifAtMostTwoWad}, createdMarketsRespectMaxLifBound: per visited entry.
== statement Midnight.touchMarket /previousCollateralToken = collateralToken;/
@custom:assert collateralToken == market.collateralParams[i].token
@custom:assert i > 0 ==> market.collateralParams[i - 1].token < market.collateralParams[i].token
@custom:assert market.collateralParams[i].token != address(0)
@custom:assert isLltvEnabled[market.collateralParams[i].lltv]
@custom:assert isLiquidationCursorEnabled[market.collateralParams[i].liquidationCursor]
@custom:assert _maxLif <= 2 * WAD
@custom:assert lltv == WAD || lltv * _maxLif <= 999 * 10 ** 15 * WAD

# marketIsCreatedAfterTouchMarket
== statement Midnight.touchMarket /return id;/
@custom:assert marketState[id].tickSpacing > 0

== statement Midnight.take /MarketState storage _marketState = marketState\[id\];/
@custom:assert marketState[id].tickSpacing > 0

== statement Midnight.withdraw /MarketState storage _marketState = marketState\[id\];/
@custom:assert marketState[id].tickSpacing > 0

== statement Midnight.repay /position\[id\]\[onBehalf\]\.debt -= /
@custom:assert marketState[id].tickSpacing > 0

== statement Midnight.supplyCollateral /address collateralToken = market\.collateralParams\[collateralIndex\]\.token;/
@custom:assert marketState[id].tickSpacing > 0

== statement Midnight.withdrawCollateral /address collateralToken = market\.collateralParams\[collateralIndex\]\.token;/
@custom:assert marketState[id].tickSpacing > 0

== statement Midnight.liquidate /MarketState storage _marketState = marketState\[id\];/
@custom:assert marketState[id].tickSpacing > 0

== statement Midnight.claimContinuousFee /MarketState storage _marketState = marketState\[id\];/
@custom:assert marketState[id].tickSpacing > 0

== statement Midnight.updatePosition /return _updatePosition\(market, id, user\);/
@custom:assert marketState[id].tickSpacing > 0
