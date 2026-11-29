# OfferTreeMembership (certora/specs/OfferTreeMembership.spec), run by
#   run-alt.sh OfferTree -- --only OfferTreeMembership.membershipSoundness
# HashLib.isLeaf's loop gets the induction that makes the proof unbounded: if
# the leaf hash is not a populated node's id, no hash the proof climbs to is
# (a node hash is keccak256 of 64 bytes, a populated internal node hashes its
# children's ids, a leaf hashes a 16-word pre-image). The predicate is
# OfferTreeSpec.node, defined in the harness at the call, so this tree is only
# for that function (OfferTree.isLeaf alone does not define it).
#targets harness/OfferTreeMembership.sol

== statement HashLib.isLeaf /for \(uint256 i = 0; i < proof.length; i\+\+\)/
@custom:invariant !OfferTreeSpec.node(leafHash) ==> !OfferTreeSpec.node(currentHash)
