// SPDX-License-Identifier: MIT
// OfferTreeMembership.spec's rule as a function of a harness over Certora's
// OfferTree (see PORT.md, section calls).
pragma solidity ^0.8.0;

import {OfferTree, Leaf} from "./OfferTree.sol";
import {HashLib, OFFER_TYPEHASH} from "../src/ratifiers/libraries/HashLib.sol";
import {OfferTreeSpecs} from "./OfferTreeSpecs.sol";

contract OfferTreeMembership is OfferTree {
    /// membershipSoundness: if a Merkle proof verifies an offer's hash against a
    /// populated root along a well-formed path, the offer's hash is a leaf node.
    /// The offer is given by HashLib.hashOffer's pre-image (l.marketHash for
    /// hashMarket(offer.market), l.callbackDataHash for keccak256(offer.callbackData)):
    /// hashOffer(offer) is keccak256(abi.encode(OFFER_TYPEHASH, <these 15 words>)).
    /// Proved for proofs of any length (Certora: loop_iter 4); the induction is
    /// HashLib.isLeaf's loop invariant (alt/OfferTree.spec).
    function membershipSoundness(Leaf memory l, bytes32 root, uint256 leafIndex, bytes32[] memory proof)
        external
        view
    {
        require(!isEmpty(root), "root is a populated node");
        require(wellFormedPath(root, leafIndex, proof.length), "the path from the root to the leaf is well-formed");
        bytes32 leafId = keccak256(
            abi.encode(
                OFFER_TYPEHASH,
                l.marketHash,
                l.buy,
                l.maker,
                l.start,
                l.expiry,
                l.tick,
                l.group,
                l.callback,
                l.callbackDataHash,
                l.receiverIfMakerIsSeller,
                l.ratifier,
                l.reduceOnly,
                l.maxUnits,
                l.maxAssets,
                l.continuousFeeCap
            )
        );
        require(isLeaf(root, leafId, leafIndex, proof), "Merkle proof verifies the offer");
        /// @custom:assert wf(leafId)
        assert(isLeafNode(leafId));
    }
}
