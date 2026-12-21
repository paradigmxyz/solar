#include specs/Math.spec
#include specs/LiquidationProfitability.spec
#include specs/LiquidationBoundedByLIF.spec
#targets src/Midnight.sol
# LiquidationProfitability and LiquidationBoundedByLIF on Midnight itself (no harness), as the
# merged-tree run sees them: the lemmas come from the statement-level broadcast-use in
# LiquidationProfitability.spec. Run with --only Midnight.liquidate.
