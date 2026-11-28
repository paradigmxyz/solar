# solar-verify gaps found by the Midnight port

## acct (accounting and fees)

- SumOfCreditsAxiomatic (all six rules): the invariant sums each lender's credit rescaled to the
  current loss factor, credit * (MAX - lossFactor) / (MAX - lastLossFactor), a rational per user.
  Certora keeps credit * PRECISION / (MAX - lastLossFactor) exactly in a ghost, with PRECISION a
  free ghost assumed divisible by every factor it meets (sound per finite trace: PRECISION = lcm).
  solar-verify ghosts are integers and start at zero, so neither an exact rational per-user ghost
  nor a ghost constant chosen per execution exists; an integer upper bound loses up to
  (MAX - lossFactor - 1) / PRECISION per update and the sum invariant no longer closes. Needs a
  Real/rational ghost sort, or an uninterpreted ghost constant with an @custom:assume per factor.
- Solvency (all four): needs (1) a token model: Certora replaces transfer/transferFrom by a CVL
  ERC20; here it would be ghost balance updates at each SafeTransferLib call site (exact-transfer
  assumption, as in Midnight's token requirements); (2) per-token sums over market ids, which
  attribute each withdrawable/collateral write to the market's loan/collateral token: needs the
  id-to-market link across transactions (Market-level hash injectivity; the auth area assumes it
  for maturity, mdMat); (3) transaction-boundary (weak) invariants for the pending fee receipt and
  the flash-loaned amounts (repay credits withdrawable before its callback and transferFrom):
  solar-verify's contract invariants hold before every external call, and nothing expresses "zero
  at the end of the outermost call".
- LossFactor.withdrawDoesNotRevert, LossFactor.liquidateLossFactorDoesNotRevert: liveness of a
  function that ends with SafeTransferLib's low-level token call; succeeds-if covers the whole
  function and a low-level call to another account may revert (Certora summarizes the transfers
  as non-reverting NONDET). Needs liveness up to a program point, or a trusted non-reverting
  summary for SafeTransferLib.

