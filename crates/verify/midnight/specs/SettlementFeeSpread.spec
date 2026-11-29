# ======================================================================== acct: SettlementFeeSpread
# certora/specs/SettlementFeeSpread.spec, asserted in take right after the assets are computed
# (offerPrice is TickLib.tickToPrice(offer.tick), _settlementFee is settlementFee(id, ttm)).
@define ACCT_WAD 1000000000000000000

# The asset amounts' definitions (mulDivDown/mulDivUp of units at the buyer and seller prices, guarded
# forms of MulDivLemmas' definitions) and the spread lemma (buyerPrice = sellerPrice + fee: the two
# amounts differ by floor to ceil of units * fee / WAD), all proved in AcctLemmas.
== statement Midnight.take /uint256 newConsumed;/
@custom:use AcctLemmas.mulDivDownDefGuarded(units, buyerPrice, ACCT_WAD)
@custom:use AcctLemmas.mulDivUpDefGuarded(units, buyerPrice, ACCT_WAD)
@custom:use AcctLemmas.mulDivDownDefGuarded(units, sellerPrice, ACCT_WAD)
@custom:use AcctLemmas.mulDivUpDefGuarded(units, sellerPrice, ACCT_WAD)
@custom:use AcctLemmas.mulDivSpread(units, sellerPrice, buyerPrice, _settlementFee, ACCT_WAD)
@custom:assert offer.buy ==> buyerPrice == offerPrice
@custom:assert !offer.buy ==> sellerPrice == offerPrice

# makerFavorableRounding.
@custom:assert offer.buy ==> buyerAssets * ACCT_WAD <= units * offerPrice
@custom:assert !offer.buy ==> sellerAssets * ACCT_WAD >= units * offerPrice
# settlementFeeSpreadBounds / settlementFeeSpreadBoundsNotCreatedMarket: the fee is the one
# take reads after touchMarket (on a new market, the loan token's defaults copied there).
@custom:assert buyerAssets - sellerAssets >= (units * _settlementFee) / ACCT_WAD
@custom:assert buyerAssets - sellerAssets <= (units * _settlementFee + ACCT_WAD - 1) / ACCT_WAD

# settlementFee does not revert on a created market (the "assert !lastReverted" of
# settlementFeeSpreadBounds): succeeds-if of harness/AcctHarness.sol acctSettlementFee (a contract on
# settlementFee itself would replace its body at every internal call).
