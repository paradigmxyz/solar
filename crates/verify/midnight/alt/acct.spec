#include specs/Math.spec
#include specs/Midnight.spec
#include specs/Role.spec
#include specs/CreatedMarkets.spec
#include specs/NotCreatedMarket.spec
#include specs/SettlementFeeBoundaries.spec
#include specs/OnlyAuthorizedCanChange.spec
#include specs/OnlyAuthorizedCanChangeUpdatedValues.spec
#include specs/AuthFrames.spec
#include specs/Acct.spec
#include specs/BalanceEffects.spec
#include specs/Consume.spec
#include specs/ContinuousFee.spec
#include specs/ContinuousFeeReverts.spec
#include specs/LossFactor.spec
#include specs/NetCredit.spec
#include specs/PostMaturityDebt.spec
#include specs/PostMaturityWithdrawable.spec
#include specs/SettlementFeeSpread.spec
#include specs/SplitPreservesAccounting.spec
#include specs/UpdateBeforeCredit.spec
#include specs/UpdatePositionView.spec
#include specs/WithdrawableMonotonicity.spec
#targets harness/AcctHarness.sol
# The acct specs with what they rest on (math's mulDiv contract, the auth area's mirrors and core
# invariants), without the other areas' specs: for iterating on the acct specs.
