#include specs/Math.spec
#include specs/LiquidationProfitability.spec
#include specs/LiquidationBoundedByLIF.spec
#include specs/Liquidate.spec
#include specs/NoDebtWithoutCollateral.spec
#targets harness/Liq.sol
# The liq area's specs alone (with the mulDiv contracts), so their obligations can be timed
# without the other areas' asserts on the same functions. specs/ applies them to the shared tree.
