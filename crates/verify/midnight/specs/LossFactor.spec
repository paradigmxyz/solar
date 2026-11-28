# ======================================================================== acct: LossFactor
# certora/specs/LossFactor.spec. onlyLiquidateChangesMarketLossFactor is the mirror aLf
# (synced only in liquidate); updatePositionSyncsLastLossFactor and the other updatePosition rules
# are ensures of harness/AcctHarness.sol (acctUpdatePosition, acctUpdateTwice, acctView).

# lossFactorChangesIffBadDebt.
== statement Midnight.liquidate /address payer = callback/
@custom:assert aLf[id] < ACCT_MAX128 ==> (marketState[id].lossFactor != aLf[id] <==> marketState[id].totalUnits < acctTU[id])

