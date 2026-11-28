# Ratification (certora/specs/Ratification.spec, confs/Ratification.conf).

== contract Midnight
# addressZeroCantAuthorize: the zero address never authorizes anyone. It never
# calls (msg.sender != 0), and setIsAuthorized needs msg.sender == onBehalf or
# isAuthorized[onBehalf][msg.sender]. Certora's preserved block assumes
# msg.sender != 0; solar-verify proves the invariant at every exit and before
# every external call (multicall kept).
@custom:invariant forall address ratificationAuthorized :: !isAuthorized[address(0)][ratificationAuthorized]

== function Midnight.take
# takeRequiresMakerConsent: a take that returns had the maker authorize the
# ratifier in the pre-state.
@custom:ensures old(isAuthorized[offer.maker][offer.ratifier])
# takeRequiresNonZeroMaker: no take returns with the zero address as maker.
@custom:ensures offer.maker != address(0)
