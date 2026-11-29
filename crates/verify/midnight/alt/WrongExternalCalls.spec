# Wrong variant of ExternalCalls counting (non-vacuity): withdraw must FAIL.
#include alt/ExternalCalls.spec
#targets harness/CallsMidnight.sol

== function Midnight.withdraw
@custom:ensures ecCalls[market.loanToken] == old(ecCalls[market.loanToken]) + 2
== function Midnight.take
@custom:ensures ecCalls[offer.market.loanToken] == old(ecCalls[offer.market.loanToken]) + 3
== function Midnight.flashLoan
@custom:ensures forall uint256 ecI :: ecI < tokens.length ==> ecCalls[tokens[ecI]] == old(ecCalls[tokens[ecI]]) + 1
