# ======================================================================== acct: Consume
# certora/specs/Consume.spec. onlySetConsumedAndTakeChangeConsumed is the mirror invariant
# aConsumed (synced only in take and setConsumed); consumeNonDecreasing is asserted at both write
# sites. aConsumed holds the value at the start of the frame.

# setConsumedOnlyAffectsOnBehalf (setConsumed makes no external call: a plain ensures).
== function Midnight.setConsumed
@custom:ensures forall address u, bytes32 g :: (u != onBehalf || g != group) ==> consumed[u][g] == old(consumed[u][g])
@custom:ensures consumed[onBehalf][group] == amount

# consumeNonDecreasing at setConsumed's write.
== statement Midnight.setConsumed /emit EventsLib.SetConsumed/
@custom:assert consumed[onBehalf][group] >= aConsumed[onBehalf][group]

# consumeNonDecreasing at take's write, takeOnlyAffectsMakerConsumed, takeConsumedBoundedByMax,
# takeConsumedDelta, takeConsumedAtMaxUnchangedUnits, takeConsumedAtMaxUnchangedAssets,
# fullyConsumedOfferRevertsOnNonTrivialTake.
== statement Midnight.take /address buyerCallback = /
@custom:assert consumed[offer.maker][offer.group] >= aConsumed[offer.maker][offer.group]
@custom:assert forall address u, bytes32 g :: (u != offer.maker || g != offer.group) ==> consumed[u][g] == aConsumed[u][g]
@custom:assert offer.maxAssets > 0 ==> consumed[offer.maker][offer.group] <= offer.maxAssets
@custom:assert offer.maxAssets == 0 ==> consumed[offer.maker][offer.group] <= offer.maxUnits
@custom:assert offer.maxAssets == 0 ==> consumed[offer.maker][offer.group] == aConsumed[offer.maker][offer.group] + units
@custom:assert offer.maxAssets == 0 && aConsumed[offer.maker][offer.group] >= offer.maxUnits ==> consumed[offer.maker][offer.group] == aConsumed[offer.maker][offer.group]
@custom:assert offer.maxUnits == 0 && aConsumed[offer.maker][offer.group] >= offer.maxAssets ==> consumed[offer.maker][offer.group] == aConsumed[offer.maker][offer.group]
@custom:assert offer.maxAssets == 0 && offer.maxUnits > 0 && aConsumed[offer.maker][offer.group] >= offer.maxUnits ==> units == 0
