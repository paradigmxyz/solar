#include specs/Math.spec
#include specs/Acct.spec
#include specs/BalanceEffects.spec
#include specs/Consume.spec
#include specs/ContinuousFee.spec
#include specs/LossFactor.spec
#include specs/NetCredit.spec
#include specs/PostMaturityDebt.spec
#include specs/PostMaturityWithdrawable.spec
#include specs/SettlementFeeSpread.spec
#include specs/UpdateBeforeCredit.spec
#include specs/UpdatePositionView.spec
#include specs/WithdrawableMonotonicity.spec
#targets harness/AcctHarness.sol
# The acct area alone (with the math area's mulDiv contract), for iterating on its specs.
